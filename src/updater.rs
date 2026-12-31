use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::Value;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RELEASES_API_URL: &str = "https://api.github.com/repos/BioBuch/Rewind/releases/latest";
pub const RELEASES_PAGE_URL: &str = "https://github.com/BioBuch/Rewind/releases";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn is_trusted_github_url(url: &str) -> bool {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") || trimmed.bytes().any(|b| b <= 0x20 || b == 0x7F) {
        return false;
    }
    let rest = &trimmed["https://".len()..];
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return false;
    }
    let (host_no_port, port_ok) = match authority.split_once(':') {
        Some((h, p)) => (h, !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())),
        None => (authority, true),
    };
    if !port_ok {
        return false;
    }
    matches!(
        host_no_port.to_ascii_lowercase().as_str(),
        "github.com"
            | "api.github.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub version: String,
    pub html_url: String,
    pub installer_url: Option<String>,
    pub installer_sha256: Option<String>,
    pub checksum_url: Option<String>,
    pub notes: String,
}

pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64, bool)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let without_build = trimmed.split('+').next().unwrap_or(trimmed);
    let has_prerelease = without_build.contains('-');
    let core = without_build.split('-').next().unwrap_or(without_build);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let second = parts.next();
    let third = parts.next();
    let (minor, patch) = match (second, third) {
        (Some(s), None) if s.len() > 1 && s.starts_with('0') => (0, s.parse::<u64>().ok()?),
        (s, p) => (
            s.unwrap_or("0").parse::<u64>().ok()?,
            p.unwrap_or("0").parse::<u64>().ok()?,
        ),
    };
    Some((major, minor, patch, !has_prerelease))
}

pub fn is_newer_version(remote_tag: &str, current: &str) -> bool {
    match (parse_semver(remote_tag), parse_semver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

fn github_curl(packaged: bool) -> Result<Command, String> {
    if packaged {
        return Err("The Microsoft Store updates this version of Rewind.".to_owned());
    }
    Ok(Command::new(crate::win_ffi::system_exe("curl.exe")))
}

pub fn check_latest_release() -> Result<Option<ReleaseInfo>, String> {
    check_latest_release_with(crate::win_ffi::is_packaged(), Command::output)
}

fn check_latest_release_with(
    packaged: bool,
    send: impl FnOnce(&mut Command) -> std::io::Result<Output>,
) -> Result<Option<ReleaseInfo>, String> {
    let mut request = github_curl(packaged)?;
    request
        .args([
            "-fsSL",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-time",
            "8",
            "-H",
            "Accept: application/vnd.github+json",
            "-A",
            "Rewind-Updater",
            RELEASES_API_URL,
        ])
        .creation_flags(CREATE_NO_WINDOW);
    let output = send(&mut request).map_err(|e| format!("Failed to check updates: {e}"))?;

    if !output.status.success() {
        return Err("Unable to reach GitHub Releases".to_owned());
    }

    let body_str = String::from_utf8_lossy(&output.stdout);
    let json: Value =
        serde_json::from_str(&body_str).map_err(|e| format!("Invalid release JSON: {e}"))?;

    let Some(tag_name) = json.get("tag_name").and_then(|v| v.as_str()) else {
        return Ok(None);
    };

    if !is_newer_version(tag_name, CURRENT_VERSION) {
        return Ok(None);
    }

    let version = tag_name.trim_start_matches(['v', 'V']).to_owned();
    let html_url = json
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or(RELEASES_PAGE_URL)
        .to_owned();
    let notes = json
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_owned();

    let mut installer_url: Option<String> = None;
    let mut installer_name = String::new();
    let mut installer_sha256: Option<String> = None;
    let mut checksum_url: Option<String> = None;
    if let Some(assets) = json.get("assets").and_then(|v| v.as_array()) {
        for asset in assets {
            let name = asset.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let dl = asset
                .get("browser_download_url")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if !dl.is_empty()
                && is_trusted_github_url(dl)
                && (name.eq_ignore_ascii_case("Rewind-Setup-x64.exe")
                    || name.to_ascii_lowercase().ends_with(".exe"))
            {
                installer_url = Some(dl.to_owned());
                installer_name = name.to_owned();
                installer_sha256 = asset
                    .get("digest")
                    .and_then(|v| v.as_str())
                    .and_then(normalize_sha256_hex);
                if name.eq_ignore_ascii_case("Rewind-Setup-x64.exe") {
                    break;
                }
            }
        }
        for asset in assets {
            let name = asset.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let dl = asset
                .get("browser_download_url")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if dl.is_empty() || !is_trusted_github_url(dl) {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            if (!installer_name.is_empty()
                && lower == format!("{}.sha256", installer_name.to_ascii_lowercase()))
                || lower == "checksums.txt"
                || lower == "sha256sums.txt"
            {
                checksum_url = Some(dl.to_owned());
                if lower.ends_with(".sha256") {
                    break;
                }
            }
        }
    }

    Ok(Some(ReleaseInfo {
        tag_name: tag_name.to_owned(),
        version,
        html_url: if is_trusted_github_url(&html_url) {
            html_url
        } else {
            RELEASES_PAGE_URL.to_owned()
        },
        installer_url,
        installer_sha256,
        checksum_url,
        notes,
    }))
}

fn normalize_sha256_hex(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let hex = trimmed
        .strip_prefix("sha256:")
        .or_else(|| trimmed.strip_prefix("SHA256:"))
        .unwrap_or(trimmed)
        .trim();
    if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(hex.to_ascii_lowercase())
    } else {
        None
    }
}

pub fn sha256_file_hex(path: &std::path::Path) -> Result<String, String> {
    use std::io::Read;
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut f = std::fs::File::open(path).map_err(|e| format!("open for sha256: {e}"))?;
    let mut total_bytes: u64 = 0;
    let mut buf = [0_u8; 64 * 1024];
    let mut rem = Vec::with_capacity(128);

    let compress = |h: &mut [u32; 8], block: &[u8]| {
        let mut w = [0_u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f0, mut g, mut h0] = *h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f0) ^ ((!e) & g);
            let t1 = h0
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h0 = g;
            g = f0;
            f0 = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f0);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(h0);
    };

    loop {
        let n = f.read(&mut buf).map_err(|e| format!("read for sha256: {e}"))?;
        if n == 0 {
            break;
        }
        total_bytes += n as u64;
        rem.extend_from_slice(&buf[..n]);
        let full = (rem.len() / 64) * 64;
        for chunk in rem[..full].as_chunks::<64>().0 {
            compress(&mut h, chunk);
        }
        rem.drain(..full);
    }

    rem.push(0x80);
    while rem.len() % 64 != 56 {
        rem.push(0);
    }
    rem.extend_from_slice(&(total_bytes * 8).to_be_bytes());
    for chunk in rem.as_chunks::<64>().0 {
        compress(&mut h, chunk);
    }

    let mut out = String::with_capacity(64);
    for word in h {
        use std::fmt::Write;
        let _ = write!(out, "{word:08x}");
    }
    Ok(out)
}

fn fetch_expected_sha256_from_url(url: &str, installer_name: &str) -> Result<String, String> {
    if !is_trusted_github_url(url) {
        return Err("Untrusted checksum URL".to_owned());
    }
    let out = github_curl(crate::win_ffi::is_packaged())?
        .args([
            "-fsSL",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--retry",
            "3",
            "--retry-delay",
            "2",
            "--max-time",
            "15",
            "-A",
            "Rewind-Updater",
            "--",
            url,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Failed to fetch checksums: {e}"))?;
    if !out.status.success() {
        return Err("Failed to download release checksum file".to_owned());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut fallback_exe_hex: Option<String> = None;
    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if let Some(first) = parts.first() {
            if let Some(hex) = normalize_sha256_hex(first) {
                if parts.len() == 1 {
                    return Ok(hex);
                }
                let fname = parts[1].trim_start_matches('*');
                if installer_name.is_empty() || fname.eq_ignore_ascii_case(installer_name) {
                    return Ok(hex);
                }
                if fallback_exe_hex.is_none() && fname.to_ascii_lowercase().ends_with(".exe") {
                    fallback_exe_hex = Some(hex);
                }
            }
        }
    }
    fallback_exe_hex.ok_or_else(|| "No matching SHA-256 entry in release checksum file".to_owned())
}

#[repr(C)]
struct WinTrustFileInfo {
    cb_struct: u32,
    pcwsz_file_path: *const u16,
    h_file: *mut std::ffi::c_void,
    pg_known_subject: *const windows::core::GUID,
}

#[repr(C)]
struct WinTrustData {
    cb_struct: u32,
    p_policy_callback_data: *mut std::ffi::c_void,
    p_sip_client_data: *mut std::ffi::c_void,
    dw_ui_choice: u32,
    fdw_revocation_checks: u32,
    dw_union_choice: u32,
    p_file: *mut WinTrustFileInfo,
    dw_state_action: u32,
    h_wvt_state_data: *mut std::ffi::c_void,
    pwsz_url_reference: *const u16,
    dw_prov_flags: u32,
    dw_ui_context: u32,
    p_signature_settings: *mut std::ffi::c_void,
}

enum AuthenticodeOutcome {
    Valid,
    Unsigned,
    Invalid(i32),
}

fn verify_authenticode_if_signed(path: &std::path::Path) -> AuthenticodeOutcome {
    use windows::core::{GUID, PCSTR, PCWSTR};
    use windows::Win32::Foundation::{FreeLibrary, HWND};
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    const TRUST_E_NOSIGNATURE: i32 = 0x800B_0100_u32 as i32;
    const WTD_UI_NONE: u32 = 2;
    const WTD_REVOKE_WHOLECHAIN: u32 = 1;
    const WTD_CHOICE_FILE: u32 = 1;
    const WTD_STATEACTION_VERIFY: u32 = 1;
    const WTD_STATEACTION_CLOSE: u32 = 2;
    const ACTION_GENERIC_VERIFY_V2: GUID = GUID::from_u128(0x00aac56b_cd44_11d0_8cc2_00c04fc295ee);

    let dll_w = crate::win_ffi::to_wide_null("wintrust.dll");
    let file_w = crate::win_ffi::to_wide_null(&path.to_string_lossy());
    unsafe {
        let Ok(hmod) = LoadLibraryW(PCWSTR(dll_w.as_ptr())) else {
            return AuthenticodeOutcome::Unsigned;
        };
        let Some(proc_addr) = GetProcAddress(hmod, PCSTR(c"WinVerifyTrust".as_ptr().cast())) else {
            let _ = FreeLibrary(hmod);
            return AuthenticodeOutcome::Unsigned;
        };
        type WinVerifyTrustFn = unsafe extern "system" fn(
            HWND,
            *mut GUID,
            *mut WinTrustData,
        ) -> i32;
        let win_verify_trust: WinVerifyTrustFn = std::mem::transmute(proc_addr);
        let mut action = ACTION_GENERIC_VERIFY_V2;
        let mut file_info = WinTrustFileInfo {
            cb_struct: std::mem::size_of::<WinTrustFileInfo>() as u32,
            pcwsz_file_path: file_w.as_ptr(),
            h_file: std::ptr::null_mut(),
            pg_known_subject: std::ptr::null(),
        };
        let mut data = WinTrustData {
            cb_struct: std::mem::size_of::<WinTrustData>() as u32,
            p_policy_callback_data: std::ptr::null_mut(),
            p_sip_client_data: std::ptr::null_mut(),
            dw_ui_choice: WTD_UI_NONE,
            fdw_revocation_checks: WTD_REVOKE_WHOLECHAIN,
            dw_union_choice: WTD_CHOICE_FILE,
            p_file: &mut file_info,
            dw_state_action: WTD_STATEACTION_VERIFY,
            h_wvt_state_data: std::ptr::null_mut(),
            pwsz_url_reference: std::ptr::null(),
            dw_prov_flags: 0,
            dw_ui_context: 0,
            p_signature_settings: std::ptr::null_mut(),
        };
        let status = win_verify_trust(HWND::default(), &mut action, &mut data);
        data.dw_state_action = WTD_STATEACTION_CLOSE;
        let _ = win_verify_trust(HWND::default(), &mut action, &mut data);
        let _ = FreeLibrary(hmod);
        match status {
            0 => AuthenticodeOutcome::Valid,
            TRUST_E_NOSIGNATURE => AuthenticodeOutcome::Unsigned,
            other => AuthenticodeOutcome::Invalid(other),
        }
    }
}

pub(crate) const CURL_STOP_WHEN_STALLED: [&str; 6] = [
    "--connect-timeout",
    "20",
    "--speed-limit",
    "1000",
    "--speed-time",
    "30",
];

pub fn updates_dir() -> PathBuf {
    crate::config::AppConfig::app_data_dir().join("updates")
}

pub fn remove_old_installers(updates_dir: &std::path::Path, min_age: std::time::Duration) {
    for entry in std::fs::read_dir(updates_dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let old_enough = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|age| age >= min_age));
        if old_enough && name.starts_with("Rewind-Setup-") && name.ends_with(".exe") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

pub fn download_and_launch_installer(info: &ReleaseInfo) -> Result<PathBuf, String> {
    github_curl(crate::win_ffi::is_packaged())?;
    let Some(url) = &info.installer_url else {
        open_url(&info.html_url);
        return Err("No installer .exe found on release; opened Releases page.".to_owned());
    };
    if !is_trusted_github_url(url) {
        return Err("Untrusted installer download URL".to_owned());
    }

    let safe_ver: String = info
        .version
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let updates_dir = updates_dir();
    let _ = std::fs::create_dir_all(&updates_dir);
    remove_old_installers(&updates_dir, std::time::Duration::ZERO);
    let dst = updates_dir.join(format!(
        "Rewind-Setup-{safe_ver}-{}.exe",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&dst);

    let dst_str = dst.to_string_lossy().into_owned();
    let status = github_curl(crate::win_ffi::is_packaged())?
        .args([
            "-fSL",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--retry",
            "3",
            "--retry-delay",
            "2",
            "-A",
            "Rewind-Updater",
            "-o",
            &dst_str,
        ])
        .args(CURL_STOP_WHEN_STALLED)
        .args(["--", url])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("Failed to download installer: {e}"))?;

    if !status.success() {
        let _ = std::fs::remove_file(&dst);
        return Err("Installer download failed".to_owned());
    }

    let meta = std::fs::metadata(&dst).map_err(|e| format!("Downloaded file missing: {e}"))?;
    if meta.len() < 100_000 {
        let _ = std::fs::remove_file(&dst);
        return Err("Downloaded installer is incomplete".to_owned());
    }
    let mut hdr = [0_u8; 2];
    if std::fs::File::open(&dst)
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut hdr))
        .is_err()
        || &hdr != b"MZ"
    {
        let _ = std::fs::remove_file(&dst);
        return Err("Downloaded file is not a valid Windows executable".to_owned());
    }

    let expected_sha = if let Some(h) = &info.installer_sha256 {
        Some(h.clone())
    } else if let Some(cs_url) = &info.checksum_url {
        let fname = url.rsplit('/').next().unwrap_or("");
        match fetch_expected_sha256_from_url(cs_url, fname) {
            Ok(h) => Some(h),
            Err(e) => {
                let _ = std::fs::remove_file(&dst);
                return Err(e);
            }
        }
    } else {
        None
    };

    if let Some(expected) = expected_sha {
        let actual = match sha256_file_hex(&dst) {
            Ok(h) => h,
            Err(e) => {
                let _ = std::fs::remove_file(&dst);
                return Err(e);
            }
        };
        if !actual.eq_ignore_ascii_case(&expected) {
            let _ = std::fs::remove_file(&dst);
            return Err("Installer SHA-256 verification failed (corrupted or tampered download)".to_owned());
        }
    } else {
        match verify_authenticode_if_signed(&dst) {
            AuthenticodeOutcome::Valid => {}
            AuthenticodeOutcome::Unsigned => {
                let _ = std::fs::remove_file(&dst);
                crate::log::warn(
                    "updater",
                    "aborted unsigned installer with no published SHA-256 digest",
                );
                return Err(
                    "Release has no SHA-256 checksum and installer is unsigned; verify manually on Releases page."
                        .to_owned(),
                );
            }
            AuthenticodeOutcome::Invalid(code) => {
                let _ = std::fs::remove_file(&dst);
                return Err(format!(
                    "Installer Authenticode signature verification failed (0x{:08X})",
                    code as u32
                ));
            }
        }
    }

    let ask = || crate::ipc::send_request(&crate::ipc::IpcRequest::ShutdownDaemon);
    if let Err(e) = stop_daemon_for_update(ask, crate::ipc::daemon_is_running, SAVE_TIME, ANSWER_TIME) {
        let _ = std::fs::remove_file(&dst);
        return Err(e);
    }

    if let Err(e) = Command::new(&dst).spawn() {
        let _ = crate::ipc::ensure_daemon_running_with_snapshot();
        return Err(format!("Failed to launch installer: {e}"));
    }

    Ok(dst)
}

const SAVE_TIME: std::time::Duration = std::time::Duration::from_secs(150);
const ANSWER_TIME: std::time::Duration = std::time::Duration::from_secs(30);

fn stop_daemon_for_update(
    ask: impl FnOnce() -> Result<crate::ipc::IpcResponse, String>,
    running: impl Fn() -> bool,
    save_time: std::time::Duration,
    answer_time: std::time::Duration,
) -> Result<(), String> {
    let wait = match ask() {
        Ok(answer) if !answer.ok => return Err(answer.message.unwrap_or_default()),
        Ok(_) => save_time,
        Err(_) => answer_time,
    };
    let deadline = std::time::Instant::now() + wait;
    while running() {
        if std::time::Instant::now() >= deadline {
            return Err("Rewind could not be closed safely. Quit it from its tray icon, then try again.".to_owned());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Ok(())
}

pub fn open_url(url: &str) {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") || trimmed.bytes().any(|b| b <= 0x20 || b == 0x7F) {
        return;
    }
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let op: Vec<u16> = "open\0".encode_utf16().collect();
    let target: Vec<u16> = std::ffi::OsStr::new(trimmed)
        .encode_wide()
        .chain(Some(0))
        .collect();
    unsafe {
        ShellExecuteW(
            None,
            PCWSTR(op.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn an_update_waits_for_the_daemon_and_never_interrupts_a_recording() {
        use crate::ipc::IpcResponse;
        let checks = std::cell::Cell::new(0);
        let running = || {
            checks.set(checks.get() + 1);
            checks.get() < 3
        };
        let recording = || Ok(IpcResponse::err("a recording is in progress"));
        let long = Duration::from_secs(60);
        let stop = |ask: &dyn Fn() -> Result<IpcResponse, String>, running: &dyn Fn() -> bool, save, answer| {
            stop_daemon_for_update(ask, running, save, answer)
        };
        assert_eq!(stop(&recording, &running, long, long), Err("a recording is in progress".to_owned()));
        assert_eq!(checks.get(), 0);
        let stopping = || Ok(IpcResponse { ok: true, ..IpcResponse::err("") });
        assert_eq!(stop(&stopping, &running, long, Duration::ZERO), Ok(()));
        assert_eq!(checks.get(), 3);
        let silent = || Err("read ipc response timed out".to_owned());
        assert_eq!(stop(&silent, &|| false, Duration::ZERO, Duration::ZERO), Ok(()), "nothing is running");
        checks.set(0);
        assert_eq!(stop(&silent, &running, Duration::ZERO, long), Ok(()), "it stopped without an answer");
        let short = Duration::from_millis(150);
        assert!(stop(&stopping, &|| true, short, long).is_err(), "still saving");
        assert!(stop(&silent, &|| true, long, short).is_err(), "no answer, still running");
    }

    #[test]
    fn a_store_build_sends_nothing_to_github() {
        let requests_sent = |packaged: bool| {
            let mut sent = Vec::new();
            let result = check_latest_release_with(packaged, |request| {
                sent.extend(request.get_args().map(|arg| arg.to_string_lossy().into_owned()));
                Err(std::io::Error::other("offline test"))
            });
            assert!(result.is_err());
            sent
        };
        assert!(requests_sent(false).contains(&RELEASES_API_URL.to_owned()));
        assert_eq!(requests_sent(true), Vec::<String>::new());
        assert!(github_curl(true).is_err());
    }

    #[test]
    fn only_old_installers_are_removed() {
        let dir = std::env::temp_dir().join(format!("rewind_updates_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let installer = dir.join("Rewind-Setup-1.4.5-2616.exe");
        let other = dir.join("notes.txt");
        std::fs::write(&installer, b"MZ").unwrap();
        std::fs::write(&other, b"x").unwrap();
        remove_old_installers(&dir, Duration::from_secs(3600));
        assert!(installer.exists(), "a download in progress must stay");
        std::thread::sleep(Duration::from_millis(20));
        remove_old_installers(&dir, Duration::from_millis(1));
        assert!(!installer.exists());
        assert!(other.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
