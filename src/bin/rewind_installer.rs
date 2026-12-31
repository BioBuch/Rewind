#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use egui::{
    Align, Color32, CursorIcon, FontId, Id, Layout, Margin, Pos2, Rect, Rounding, Sense, Stroke,
    Ui, Vec2, ViewportCommand, Visuals,
};
use rewind::win_ffi::{apply_win11_rounded_corners_to_active_window, pick_install_folder_dialog};

const PAYLOAD_REWIND_UI: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/rewind.exe.lzms"));
const PAYLOAD_REWIND_DAEMON: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/rewind-daemon.exe.lzms"));
const PAYLOAD_REWIND_SNIP: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/rewind-snip.exe.lzms"));

const BG_BASE: Color32 = Color32::from_rgb(9, 9, 11);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(250, 250, 250);
const TEXT_MUTED: Color32 = Color32::from_rgb(161, 161, 170);
const CARD_BG: Color32 = Color32::from_rgb(17, 17, 19);
const SURFACE_MUTED: Color32 = Color32::from_rgb(24, 24, 27);
const BORDER_COL: Color32 = Color32::from_rgb(39, 39, 42);
const ACCENT_BLUE: Color32 = Color32::from_rgb(59, 130, 246);
const ACCENT_BLUE_HOVER: Color32 = Color32::from_rgb(96, 165, 250);
const DESTRUCTIVE: Color32 = Color32::from_rgb(220, 38, 38);
const DESTRUCTIVE_HOVER: Color32 = Color32::from_rgb(239, 68, 68);
const EMERALD: Color32 = Color32::from_rgb(16, 185, 129);

enum SetupPhase {
    Ready,
    Installing {
        progress: Arc<AtomicU32>,
        result: Arc<Mutex<Option<Result<String, String>>>>,
    },
    Done {
        done_at: f64,
    },
    Error(String),
}

type InstallJob = (Arc<AtomicU32>, Arc<Mutex<Option<Result<String, String>>>>);

static RUNNING_INSTALL: Mutex<Option<InstallJob>> = Mutex::new(None);

fn opening_phase() -> SetupPhase {
    match RUNNING_INSTALL.lock().ok().and_then(|job| job.clone()) {
        Some((progress, result)) => SetupPhase::Installing { progress, result },
        None => SetupPhase::Ready,
    }
}

struct InstallerApp {
    install_dir: String,
    portable: bool,
    fresh_install: bool,
    phase: SetupPhase,
    pending_self_cleanup: Arc<Mutex<Option<(PathBuf, Vec<PathBuf>)>>>,
    corners_applied: bool,
    opened_at: Option<f64>,
    logo_blue_tex: egui::TextureHandle,
    logo_red_tex: egui::TextureHandle,
    glow_tex: egui::TextureHandle,
}

fn recorded_install_dirs() -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(out) = Command::new(rewind::win_ffi::system_exe("reg.exe"))
        .args(["query", UNINSTALL_KEY, "/v", "InstallLocation"])
        .creation_flags(0x0800_0000)
        .output()
    {
        let stdout = String::from_utf8_lossy(&out.stdout);
        for line in stdout.lines() {
            if let Some(idx) = line.find("REG_SZ") {
                let val = line[idx + 6..].trim();
                if !val.is_empty() {
                    candidates.push(PathBuf::from(val));
                }
            }
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(PathBuf::from(local).join("Programs").join("Rewind"));
    }
    candidates
}

fn detect_existing_install() -> Option<(String, bool)> {
    let mut candidates = recorded_install_dirs();
    if let Ok(me) = std::env::current_exe() {
        if let Some(dir) = me.parent() {
            candidates.push(dir.to_path_buf());
        }
    }
    for dir in candidates {
        if dir.join("rewind.exe").exists() {
            let portable = dir.join("portable.flag").exists();
            return Some((dir.to_string_lossy().into_owned(), portable));
        }
    }
    None
}

fn default_install_target() -> (String, bool) {
    detect_existing_install().unwrap_or_else(|| {
        let dir = std::env::var("LOCALAPPDATA")
            .map(|p| PathBuf::from(p).join("Programs").join("Rewind"))
            .unwrap_or_else(|_| PathBuf::from(r"C:\Rewind"))
            .to_string_lossy()
            .into_owned();
        (dir, false)
    })
}

impl InstallerApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        pending_self_cleanup: Arc<Mutex<Option<(PathBuf, Vec<PathBuf>)>>>,
    ) -> Self {
        setup_fonts(&cc.egui_ctx);
        apply_visuals(&cc.egui_ctx);
        let (default_dir, portable) = default_install_target();
        let logo_blue_rgba =
            rewind::app_icon::render_icon_rgba(rewind::config::AccentColor::Blue.color(), 128);
        let logo_blue_tex = cc.egui_ctx.load_texture(
            "rewind_setup_logo_blue",
            egui::ColorImage::from_rgba_unmultiplied([128, 128], &logo_blue_rgba),
            egui::TextureOptions::LINEAR,
        );
        let logo_red_rgba =
            rewind::app_icon::render_icon_rgba(DESTRUCTIVE_HOVER, 128);
        let logo_red_tex = cc.egui_ctx.load_texture(
            "rewind_setup_logo_red",
            egui::ColorImage::from_rgba_unmultiplied([128, 128], &logo_red_rgba),
            egui::TextureOptions::LINEAR,
        );
        let glow_tex = build_radial_glow_texture(&cc.egui_ctx);
        Self {
            install_dir: default_dir,
            portable,
            fresh_install: false,
            phase: opening_phase(),
            pending_self_cleanup,
            corners_applied: false,
            opened_at: None,
            logo_blue_tex,
            logo_red_tex,
            glow_tex,
        }
    }

    fn start_install(&mut self) {
        let dir = self.install_dir.clone();
        let portable = self.portable;
        let fresh_install = self.fresh_install;
        let progress = Arc::new(AtomicU32::new(10));
        let result = Arc::new(Mutex::new(None));
        let p_bg = Arc::clone(&progress);
        let r_bg = Arc::clone(&result);
        let cleanup_bg = Arc::clone(&self.pending_self_cleanup);
        std::thread::spawn(move || {
            let res = perform_install(&dir, portable, fresh_install, &p_bg, true, &cleanup_bg);
            if let Ok(mut guard) = r_bg.lock() {
                *guard = Some(res);
            }
        });
        if let Ok(mut job) = RUNNING_INSTALL.lock() {
            *job = Some((Arc::clone(&progress), Arc::clone(&result)));
        }
        self.phase = SetupPhase::Installing { progress, result };
    }
}

fn clear_readonly(path: &Path) {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{
        GetFileAttributesW, SetFileAttributesW, FILE_ATTRIBUTE_READONLY, INVALID_FILE_ATTRIBUTES,
    };

    let wide = rewind::win_ffi::to_wide_null(&path.to_string_lossy());
    unsafe {
        let attrs = GetFileAttributesW(PCWSTR(wide.as_ptr()));
        if attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_READONLY.0) != 0 {
            let _ = SetFileAttributesW(
                PCWSTR(wide.as_ptr()),
                windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(
                    attrs & !FILE_ATTRIBUTE_READONLY.0,
                ),
            );
        }
    }
}

fn write_with_retry(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut last_err = None;
    for attempt in 0..8 {
        clear_readonly(path);
        match fs::write(path, data) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                if attempt < 7 {
                    std::thread::sleep(std::time::Duration::from_millis(120));
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("write failed")))
}

fn copy_with_retry(src: &Path, dst: &Path) -> std::io::Result<()> {
    let mut last_err = None;
    for attempt in 0..8 {
        clear_readonly(dst);
        match fs::copy(src, dst) {
            Ok(_) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                if attempt < 7 {
                    std::thread::sleep(std::time::Duration::from_millis(120));
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("copy failed")))
}

fn process_session(pid: u32) -> Option<u32> {
    let mut session = 0_u32;
    unsafe { windows::Win32::System::RemoteDesktop::ProcessIdToSessionId(pid, &mut session) }
        .ok()
        .map(|()| session)
}

fn running_rewind_processes() -> Vec<(u32, String)> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let mut found = Vec::new();
    let self_pid = std::process::id();
    let self_session = process_session(self_pid);
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return found;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                if entry.th32ProcessID != self_pid {
                    let len = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                    if (name.eq_ignore_ascii_case("rewind.exe")
                        || name.eq_ignore_ascii_case("rewind-daemon.exe")
                        || name.eq_ignore_ascii_case("rewind-snip.exe"))
                        && process_session(entry.th32ProcessID) == self_session
                    {
                        found.push((entry.th32ProcessID, name));
                    }
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    found
}

fn has_daemon(running: &[(u32, String)]) -> bool {
    running.iter().any(|(_, name)| name.eq_ignore_ascii_case("rewind-daemon.exe"))
}

fn wait_for_rewind_exit(timeout_ms: u64, only_daemon: bool) -> Vec<(u32, String)> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    loop {
        let running = running_rewind_processes();
        let done = if only_daemon { !has_daemon(&running) } else { running.is_empty() };
        if done || std::time::Instant::now() >= deadline {
            return running;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

fn close_rewind_ui_windows() {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
    };

    unsafe extern "system" fn enum_proc(hwnd: HWND, self_pid: LPARAM) -> BOOL {
        let mut pid = 0_u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != 0
            && pid != self_pid.0 as u32
            && rewind::win_ffi::is_hwnd_process_exe(hwnd, "rewind.exe")
        {
            let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        BOOL(1)
    }

    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(std::process::id() as isize));
    }
}

fn stop_running(
    accepted: bool,
    allow_force: bool,
    wait: &dyn Fn(u64, bool) -> Vec<(u32, String)>,
    force_stop: &dyn Fn(bool),
) -> Vec<(u32, String)> {
    if accepted {
        wait(if allow_force { 30_000 } else { 150_000 }, true);
    }
    let running = wait(4_000, false);
    if running.is_empty() || (has_daemon(&running) && !allow_force) {
        return running;
    }
    force_stop(allow_force);
    wait(4_000, false)
}

fn stop_all_rewind_processes(allow_force_if_recording: bool) -> Result<(), String> {
    let shutdown_res = rewind::ipc::send_request(&rewind::ipc::IpcRequest::ShutdownDaemon);
    if let Ok(resp) = &shutdown_res {
        if !resp.ok && !allow_force_if_recording {
            let msg = resp
                .message
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("A recording is in progress. Stop recording first, then try again.")
                .to_owned();
            return Err(msg);
        }
    }
    close_rewind_ui_windows();
    let accepted = matches!(&shutdown_res, Ok(resp) if resp.ok);
    let remaining =
        stop_running(accepted, allow_force_if_recording, &wait_for_rewind_exit, &force_stop_rewind_fallback);
    if !remaining.is_empty() {
        let elevated: Vec<u32> = if runs_as_admin(std::process::id()) {
            Vec::new()
        } else {
            remaining.iter().map(|p| p.0).filter(|&pid| runs_as_admin(pid)).collect()
        };
        return Err(still_running_message(&remaining, &elevated));
    }
    Ok(())
}

fn runs_as_admin(pid: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, E_ACCESSDENIED, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    unsafe {
        let process = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(process) => process,
            Err(e) => return e.code() == E_ACCESSDENIED,
        };
        let mut token = HANDLE::default();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        let _ = CloseHandle(process);
        if let Err(e) = opened {
            return e.code() == E_ACCESSDENIED;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0;
        let read = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        );
        let _ = CloseHandle(token);
        read.is_ok() && elevation.TokenIsElevated != 0
    }
}

fn still_running_message(remaining: &[(u32, String)], elevated: &[u32]) -> String {
    let names = |only_elevated: bool| {
        let mut names: Vec<String> = remaining
            .iter()
            .filter(|(pid, _)| !only_elevated || elevated.contains(pid))
            .map(|(_, name)| name.to_ascii_lowercase())
            .collect();
        names.sort_unstable();
        names.dedup();
        names.join(", ")
    };
    let blocked = names(true);
    if blocked.is_empty() {
        return format!("Rewind is still running ({}). Close it first and try again.", names(false));
    }
    format!(
        "{blocked} is running as Administrator, so Setup cannot close it. Quit Rewind from its tray icon, or run Setup as Administrator, then try again."
    )
}

fn force_stop_rewind_fallback(include_daemon: bool) {
    let taskkill = rewind::win_ffi::system_exe("taskkill.exe");
    let _ = Command::new(&taskkill)
        .args(["/F", "/IM", "rewind.exe", "/IM", "rewind-snip.exe"])
        .args(if include_daemon { &["/IM", "rewind-daemon.exe"][..] } else { &[] })
        .creation_flags(0x0800_0000)
        .output();
    std::thread::sleep(std::time::Duration::from_millis(250));
}

fn decompress_lzms(compressed: &[u8], label: &str) -> Result<Vec<u8>, String> {
    use windows::Win32::Storage::Compression::{
        CloseDecompressor, CreateDecompressor, Decompress, COMPRESS_ALGORITHM_LZMS,
    };

    unsafe {
        let mut handle = Default::default();
        CreateDecompressor(COMPRESS_ALGORITHM_LZMS, None, &mut handle)
            .map_err(|e| format!("Failed to initialize {label} decompressor: {e}"))?;

        let mut decompressed_size: usize = 0;
        let _ = Decompress(
            handle,
            Some(compressed.as_ptr().cast()),
            compressed.len(),
            None,
            0,
            Some(&mut decompressed_size),
        );
        if decompressed_size == 0 {
            let _ = CloseDecompressor(handle);
            return Err(format!("Failed to query {label} decompressed size"));
        }

        let mut out = vec![0u8; decompressed_size];
        let mut actual_size: usize = 0;
        let res = Decompress(
            handle,
            Some(compressed.as_ptr().cast()),
            compressed.len(),
            Some(out.as_mut_ptr().cast()),
            out.len(),
            Some(&mut actual_size),
        );
        let _ = CloseDecompressor(handle);
        res.map_err(|e| format!("Failed to decompress {label}: {e}"))?;
        out.truncate(actual_size);
        Ok(out)
    }
}

fn perform_install(
    install_dir: &str,
    portable: bool,
    fresh_install: bool,
    progress: &AtomicU32,
    launch_ui: bool,
    pending_self_cleanup: &Mutex<Option<(PathBuf, Vec<PathBuf>)>>,
) -> Result<String, String> {
    if PAYLOAD_REWIND_UI.len() < 1024
        || PAYLOAD_REWIND_DAEMON.len() < 1024
        || PAYLOAD_REWIND_SNIP.len() < 1024
    {
        return Err("Installer payloads are missing or incomplete".to_owned());
    }
    let ui_bytes = decompress_lzms(PAYLOAD_REWIND_UI, "rewind.exe")?;
    let daemon_bytes = decompress_lzms(PAYLOAD_REWIND_DAEMON, "rewind-daemon.exe")?;
    let snip_bytes = Some(decompress_lzms(PAYLOAD_REWIND_SNIP, "rewind-snip.exe")?);
    let trimmed = install_dir.trim().trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        return Err("Please choose an install folder".to_owned());
    }
    let target = PathBuf::from(trimmed);
    fs::create_dir_all(&target).map_err(|e| format!("Failed to create folder: {e}"))?;
    progress.store(22, Ordering::Release);

    stop_all_rewind_processes(false)?;
    if fresh_install {
        let prev_dirs = existing_install_dirs_for_cleanup(&target);
        let mut all_install_dirs = vec![target.clone()];
        all_install_dirs.extend(prev_dirs.iter().cloned());
        let keep_other_install = portable && !prev_dirs.is_empty();
        let prev_for_wipe = if keep_other_install { Vec::new() } else { prev_dirs };
        let appdata_dirs = if keep_other_install {
            Vec::new()
        } else {
            rewind_appdata_dirs(&all_install_dirs)
        };
        let active_data_dir = if portable {
            Some(target.join("data"))
        } else {
            std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("Rewind"))
        };
        let current_exe = std::env::current_exe().ok();
        let cleanup = wipe_keeping_media_folders(
            &target,
            &prev_for_wipe,
            &appdata_dirs,
            current_exe.as_deref(),
            active_data_dir.as_deref(),
        )?;
        if !keep_other_install {
            remove_shortcuts_and_registry();
            let _ = rewind::win_ffi::set_win_shift_s_disabled(false);
        }
        if let Some(deferred) = cleanup {
            if let Ok(mut guard) = pending_self_cleanup.lock() {
                *guard = Some(deferred);
            }
        }
        fs::create_dir_all(&target).map_err(|e| format!("Failed to create folder: {e}"))?;
    }
    progress.store(42, Ordering::Release);

    let ui_exe = target.join("rewind.exe");
    let daemon_exe = target.join("rewind-daemon.exe");

    if write_with_retry(&ui_exe, &ui_bytes).is_err() {
        stop_all_rewind_processes(false)?;
        write_with_retry(&ui_exe, &ui_bytes)
            .map_err(|e| format!("Failed to write rewind.exe: {e}"))?;
    }
    progress.store(64, Ordering::Release);

    if write_with_retry(&daemon_exe, &daemon_bytes).is_err() {
        stop_all_rewind_processes(false)?;
        write_with_retry(&daemon_exe, &daemon_bytes)
            .map_err(|e| format!("Failed to write rewind-daemon.exe: {e}"))?;
    }
    if let Some(snip_data) = snip_bytes {
        let snip_exe = target.join("rewind-snip.exe");
        if write_with_retry(&snip_exe, &snip_data).is_err() {
            stop_all_rewind_processes(false)?;
            write_with_retry(&snip_exe, &snip_data)
                .map_err(|e| format!("Failed to write rewind-snip.exe: {e}"))?;
        }
    }
    progress.store(78, Ordering::Release);

    let ico_path = target.join("rewind.ico");
    let _ = write_with_retry(&ico_path, &rewind::app_icon::default_ico_bytes());

    let flag_path = target.join("portable.flag");
    let dir_str = target.to_string_lossy().into_owned();
    if portable {
        write_with_retry(&flag_path, b"portable\n")
            .map_err(|e| format!("Failed to write portable.flag: {e}"))?;
        let _ = fs::create_dir_all(target.join("data"));
        progress.store(96, Ordering::Release);
    } else {
        let _ = fs::remove_file(&flag_path);
        if let Ok(profile) = std::env::var("USERPROFILE") {
            let lnk = PathBuf::from(profile).join("Desktop").join("Rewind.lnk");
            create_shortcut(&ui_exe, &lnk, &target, &ico_path);
        }

        if let Ok(appdata) = std::env::var("APPDATA") {
            let prog_dir = PathBuf::from(appdata)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
                .join("Rewind");
            let _ = fs::create_dir_all(&prog_dir);
            let lnk = prog_dir.join("Rewind.lnk");
            create_shortcut(&ui_exe, &lnk, &target, &ico_path);
        }
        progress.store(90, Ordering::Release);

        let uninstaller = target.join("Rewind-Uninstall.exe");
        if let Ok(me) = std::env::current_exe() {
            let same = normalize_win_path(&me) == normalize_win_path(&uninstaller);
            if !same {
                copy_with_retry(&me, &uninstaller)
                    .map_err(|e| format!("Failed to write Rewind-Uninstall.exe: {e}"))?;
            }
        }
        reg_add(UNINSTALL_KEY, "DisplayName", "Rewind");
        reg_add(UNINSTALL_KEY, "DisplayVersion", env!("CARGO_PKG_VERSION"));
        reg_add(UNINSTALL_KEY, "Publisher", "BioBuch");
        reg_add(UNINSTALL_KEY, "InstallLocation", &dir_str);
        reg_add(UNINSTALL_KEY, "DisplayIcon", &ico_path.to_string_lossy());
        reg_add(
            UNINSTALL_KEY,
            "UninstallString",
            &format!("\"{}\" --uninstall", uninstaller.to_string_lossy()),
        );
        reg_add(
            UNINSTALL_KEY,
            "QuietUninstallString",
            &format!("\"{}\" --uninstall --quiet", uninstaller.to_string_lossy()),
        );
        reg_add_dword(UNINSTALL_KEY, "NoModify", 1);
        reg_add_dword(UNINSTALL_KEY, "NoRepair", 1);
        progress.store(96, Ordering::Release);
    }

    let _ = Command::new(&daemon_exe).current_dir(&target).spawn();
    if launch_ui {
        let _ = Command::new(&ui_exe).current_dir(&target).spawn();
    }
    progress.store(100, Ordering::Release);

    Ok(dir_str)
}

fn create_shortcut(target_exe: &Path, lnk_path: &Path, work_dir: &Path, icon_path: &Path) {
    let script = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}');$s.TargetPath='{}';$s.WorkingDirectory='{}';$s.IconLocation='{}';$s.Description='Rewind';$s.Save()",
        lnk_path.to_string_lossy().replace('\'', "''"),
        target_exe.to_string_lossy().replace('\'', "''"),
        work_dir.to_string_lossy().replace('\'', "''"),
        icon_path.to_string_lossy().replace('\'', "''"),
    );
    let _ = Command::new(rewind::win_ffi::system_exe("WindowsPowerShell\\v1.0\\powershell.exe"))
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
        .creation_flags(0x0800_0000)
        .output();
}

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

impl eframe::App for InstallerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.corners_applied {
            self.corners_applied = apply_win11_rounded_corners_to_active_window();
        }

        let now = ctx.input(|i| i.time);
        let start = *self.opened_at.get_or_insert(now);
        let intro_t = ease_out_cubic(((now - start) / 0.42) as f32);
        if intro_t < 1.0 {
            ctx.request_repaint();
        }

        let finished = match &self.phase {
            SetupPhase::Installing { result, .. } => {
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
                result.lock().ok().and_then(|mut g| g.take())
            }
            _ => None,
        };
        if let Some(res) = finished {
            if let Ok(mut job) = RUNNING_INSTALL.lock() {
                *job = None;
            }
            match res {
                Ok(_) => self.phase = SetupPhase::Done { done_at: now },
                Err(e) => self.phase = SetupPhase::Error(short_error(&e)),
            }
        }

        if let SetupPhase::Done { done_at } = self.phase {
            if now - done_at >= 12.0 {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
            }
        }

        let fresh_t = ctx.animate_bool_with_time(Id::new("fresh_theme_t"), self.fresh_install, 0.28);
        let theme = ThemePalette::lerped(fresh_t);

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(theme.bg_base)
                    .inner_margin(Margin::same(0.0)),
            )
            .show(ctx, |ui| {
                let win_rect = ctx.screen_rect();
                ui.painter().rect_stroke(
                    win_rect.shrink(0.5),
                    Rounding::same(8.0),
                    Stroke::new(1.0_f32, theme.border_col),
                );

                let title_rect =
                    Rect::from_min_size(win_rect.left_top(), Vec2::new(win_rect.width(), 44.0));
                let drag_resp = ui.interact(
                    Rect::from_min_size(win_rect.left_top(), Vec2::new(win_rect.width() - 48.0, 44.0)),
                    Id::new("setup_drag"),
                    Sense::click_and_drag(),
                );
                if drag_resp.drag_started() {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }

                ui.allocate_new_ui(
                    egui::UiBuilder::new().max_rect(title_rect.shrink2(Vec2::new(18.0, 8.0))),
                    |ui| {
                        ui.horizontal_centered(|ui| {
                            ui.label(
                                egui::RichText::new("Rewind Setup")
                                    .size(11.5)
                                    .color(TEXT_MUTED),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let (cr, cresp) =
                                    ui.allocate_exact_size(Vec2::new(26.0, 26.0), Sense::click());
                                let hover_t = ctx.animate_bool_with_time(
                                    Id::new("setup_close_h"),
                                    cresp.hovered(),
                                    0.12,
                                );
                                if hover_t > 0.01 {
                                    ui.painter().rect_filled(
                                        cr,
                                        Rounding::same(8.0),
                                        Color32::from_rgba_unmultiplied(
                                            36,
                                            44,
                                            62,
                                            (hover_t * 255.0) as u8,
                                        ),
                                    );
                                }
                                ui.painter().text(
                                    cr.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "✕",
                                    FontId::proportional(11.5),
                                    TEXT_MUTED.lerp_to_gamma(TEXT_PRIMARY, hover_t),
                                );
                                if cresp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    ctx.send_viewport_cmd(ViewportCommand::Close);
                                }
                            });
                        });
                    },
                );

                let y_shift = (1.0 - intro_t) * 12.0;
                let alpha = (intro_t * 255.0) as u8;
                let body_rect = Rect::from_min_max(
                    Pos2::new(win_rect.left() + 40.0, title_rect.bottom() + 4.0 + y_shift),
                    Pos2::new(win_rect.right() - 40.0, win_rect.bottom() - 20.0),
                );
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(body_rect), |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(22.0);
                        let is_installing = matches!(self.phase, SetupPhase::Installing { .. });
                        let pulse = if is_installing {
                            ((now * 2.4).sin() * 0.5 + 0.5) as f32
                        } else {
                            0.0
                        };

                        let badge_center = Pos2::new(
                            ui.available_rect_before_wrap().center().x,
                            ui.cursor().top() + 34.0,
                        );
                        let _ = ui.allocate_exact_size(Vec2::new(72.0, 68.0), Sense::hover());

                        let (glow_r, glow_g, glow_b, base_a) =
                            if matches!(self.phase, SetupPhase::Done { .. }) {
                                (16, 185, 129, 115.0 * intro_t)
                            } else {
                                let r = (59.0 + (239.0 - 59.0) * fresh_t) as u8;
                                let g = (130.0 + (68.0 - 130.0) * fresh_t) as u8;
                                let b = (246.0 + (68.0 - 246.0) * fresh_t) as u8;
                                (r, g, b, (95.0 + pulse * 35.0) * intro_t)
                            };
                        let glow_rect = Rect::from_center_size(
                            badge_center,
                            Vec2::splat(168.0 + pulse * 10.0),
                        );
                        ui.painter().image(
                            self.glow_tex.id(),
                            glow_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::from_rgba_unmultiplied(
                                glow_r,
                                glow_g,
                                glow_b,
                                base_a.round().clamp(0.0, 255.0) as u8,
                            ),
                        );

                        let logo_rect = Rect::from_center_size(badge_center, Vec2::splat(64.0));
                        let blue_a = ((alpha as f32) * (1.0 - fresh_t)).round() as u8;
                        let red_a = ((alpha as f32) * fresh_t).round() as u8;
                        if blue_a > 0 {
                            ui.painter().image(
                                self.logo_blue_tex.id(),
                                logo_rect,
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::from_rgba_unmultiplied(255, 255, 255, blue_a),
                            );
                        }
                        if red_a > 0 {
                            ui.painter().image(
                                self.logo_red_tex.id(),
                                logo_rect,
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::from_rgba_unmultiplied(255, 255, 255, red_a),
                            );
                        }

                        if let SetupPhase::Done { done_at } = self.phase {
                            let chk_t = ease_out_cubic(((now - done_at) / 0.36) as f32);
                            let check_center = badge_center + Vec2::new(22.0, 22.0);
                            ui.painter().circle_filled(check_center, 11.0, EMERALD);
                            ui.painter().circle_stroke(check_center, 11.0, Stroke::new(2.0_f32, theme.bg_base));
                            let p1 = check_center + Vec2::new(-4.5, 0.5);
                            let p2 = check_center + Vec2::new(-1.0, 4.0);
                            let p3 = check_center + Vec2::new(5.0, -3.5);
                            let s1 = (chk_t * 2.0).min(1.0);
                            if s1 > 0.0 {
                                ui.painter().line_segment([p1, p1.lerp(p2, s1)], Stroke::new(2.0_f32, theme.bg_base));
                            }
                            if chk_t > 0.5 {
                                let s2 = ((chk_t - 0.5) * 2.0).min(1.0);
                                ui.painter().line_segment([p2, p2.lerp(p3, s2)], Stroke::new(2.0_f32, theme.bg_base));
                            }
                        }

                        ui.add_space(14.0);
                        ui.label(
                            egui::RichText::new("Rewind")
                                .size(24.0)
                                .strong()
                                .color(Color32::from_rgba_unmultiplied(248, 250, 252, alpha)),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new("A clipping software")
                                .size(13.0)
                                .color(Color32::from_rgba_unmultiplied(148, 163, 184, alpha)),
                        );
                        ui.add_space(20.0);

                        match &self.phase {
                            SetupPhase::Ready => {
                                let row_w = 440.0;
                                let btn_w = 78.0;
                                let gap = 8.0;
                                let input_w = row_w - btn_w - gap;
                                let row_h = 38.0;
                                let row_rect = Rect::from_center_size(
                                    Pos2::new(
                                        ui.available_rect_before_wrap().center().x,
                                        ui.cursor().top() + row_h * 0.5,
                                    ),
                                    Vec2::new(row_w, row_h),
                                );
                                let _ = ui.allocate_exact_size(Vec2::new(row_w, row_h), Sense::hover());
                                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(row_rect), |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = gap;
                                        let (in_rect, _) = ui.allocate_exact_size(
                                            Vec2::new(input_w, row_h),
                                            Sense::hover(),
                                        );
                                        ui.painter().rect_filled(
                                            in_rect,
                                            Rounding::same(10.0),
                                            theme.card_bg,
                                        );
                                        ui.painter().rect_stroke(
                                            in_rect,
                                            Rounding::same(10.0),
                                            Stroke::new(1.0_f32, theme.border_col),
                                        );
                                        let text_rect = Rect::from_center_size(
                                            in_rect.center(),
                                            Vec2::new(input_w - 24.0, 20.0),
                                        );
                                        ui.allocate_new_ui(
                                            egui::UiBuilder::new().max_rect(text_rect),
                                            |ui| {
                                                ui.centered_and_justified(|ui| {
                                                    ui.add(
                                                        egui::TextEdit::singleline(
                                                            &mut self.install_dir,
                                                        )
                                                        .desired_width(input_w - 24.0)
                                                        .frame(false)
                                                        .text_color(TEXT_PRIMARY)
                                                        .font(FontId::proportional(12.0)),
                                                    );
                                                });
                                            },
                                        );
                                        if shadcn_button(
                                            ui,
                                            "Browse",
                                            BtnStyle::Secondary,
                                            &theme,
                                            1.0,
                                            Vec2::new(btn_w, row_h),
                                        ) {
                                            if let Some(chosen) = pick_install_folder_dialog() {
                                                let p = PathBuf::from(&chosen);
                                                self.install_dir = if p
                                                    .file_name()
                                                    .and_then(|n| n.to_str())
                                                    .map(|n| n.eq_ignore_ascii_case("Rewind"))
                                                    .unwrap_or(false)
                                                {
                                                    chosen
                                                } else {
                                                    p.join("Rewind").to_string_lossy().into_owned()
                                                };
                                            }
                                        }
                                    });
                                });

                                let existing_dir = Path::new(self.install_dir.trim());
                                let is_installed = existing_dir.join("rewind.exe").exists();
                                if is_installed {
                                    self.portable = existing_dir.join("portable.flag").exists();
                                    ui.add_space(12.0);
                                    let msg = if self.portable {
                                        "Existing portable installation detected"
                                    } else {
                                        "Existing installation detected"
                                    };
                                    let badge_w = if self.portable { 228.0 } else { 184.0 };
                                    let (badge_r, _) = ui.allocate_exact_size(Vec2::new(badge_w, 24.0), Sense::hover());
                                    ui.painter().rect_filled(badge_r, Rounding::same(999.0), theme.surface_muted);
                                    ui.painter().rect_stroke(badge_r, Rounding::same(999.0), Stroke::new(1.0_f32, theme.border_col));
                                    ui.painter().text(
                                        badge_r.center(),
                                        egui::Align2::CENTER_CENTER,
                                        msg,
                                        FontId::proportional(11.0),
                                        TEXT_MUTED,
                                    );
                                    ui.add_space(14.0);
                                    fresh_install_checkbox_ui(ui, &mut self.fresh_install, &theme, fresh_t);
                                    ui.add_space(14.0);
                                    let btn_alpha = ((fresh_t * 2.0 - 1.0).abs()).max(0.15);
                                    let btn_lbl = if fresh_t >= 0.5 { "Clean Install" } else { "Update" };
                                    if shadcn_button(ui, btn_lbl, BtnStyle::Primary, &theme, btn_alpha, Vec2::new(440.0, 40.0)) {
                                        self.start_install();
                                    }
                                    ui.add_space(12.0);
                                    fresh_install_disclaimer_ui(ui, fresh_t);
                                } else {
                                    ui.add_space(12.0);
                                    let mode_t = ctx.animate_bool_with_time(
                                        Id::new("inst_mode_t"),
                                        self.portable,
                                        0.2,
                                    );
                                    let tabs_w = 244.0;
                                    let tabs_rect = Rect::from_center_size(
                                        Pos2::new(
                                            ui.available_rect_before_wrap().center().x,
                                            ui.cursor().top() + 18.0,
                                        ),
                                        Vec2::new(tabs_w, 36.0),
                                    );
                                    let _ = ui.allocate_exact_size(Vec2::new(tabs_w, 36.0), Sense::hover());
                                    ui.painter().rect_filled(tabs_rect, Rounding::same(10.0), theme.surface_muted);
                                    ui.painter().rect_stroke(tabs_rect, Rounding::same(10.0), Stroke::new(1.0_f32, theme.border_col));

                                    let tab_w = (tabs_w - 8.0) * 0.5;
                                    let pill_x = tabs_rect.left() + 4.0 + mode_t * tab_w;
                                    let active_pill = Rect::from_min_size(
                                        Pos2::new(pill_x, tabs_rect.top() + 4.0),
                                        Vec2::new(tab_w, 28.0),
                                    );
                                    ui.painter().rect_filled(
                                        active_pill,
                                        Rounding::same(7.0),
                                        theme.border_col,
                                    );

                                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(tabs_rect.shrink(4.0)), |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 0.0;
                                            let r1 = ui.allocate_exact_size(Vec2::new(tab_w, 28.0), Sense::click()).1;
                                            ui.painter().text(
                                                r1.rect.center(),
                                                egui::Align2::CENTER_CENTER,
                                                "Standard",
                                                FontId::proportional(12.0),
                                                TEXT_MUTED.lerp_to_gamma(TEXT_PRIMARY, 1.0 - mode_t),
                                            );
                                            if r1.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                self.portable = false;
                                            }
                                            let r2 = ui.allocate_exact_size(Vec2::new(tab_w, 28.0), Sense::click()).1;
                                            ui.painter().text(
                                                r2.rect.center(),
                                                egui::Align2::CENTER_CENTER,
                                                "Portable",
                                                FontId::proportional(12.0),
                                                TEXT_MUTED.lerp_to_gamma(TEXT_PRIMARY, mode_t),
                                            );
                                            if r2.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                self.portable = true;
                                            }
                                        });
                                    });

                                    ui.add_space(8.0);
                                    let text_fade = (mode_t * 2.0 - 1.0).abs();
                                    let show_portable_copy = mode_t >= 0.5;
                                    let mode_hint = if show_portable_copy {
                                        "Self-contained folder (data/ + portable.flag), no shortcuts or registry"
                                    } else {
                                        "Creates Start Menu & Desktop shortcuts + Add/Remove Programs entry"
                                    };
                                    ui.label(
                                        egui::RichText::new(mode_hint)
                                            .size(11.0)
                                            .color(TEXT_MUTED.linear_multiply(text_fade)),
                                    );

                                    ui.add_space(10.0);
                                    fresh_install_checkbox_ui(ui, &mut self.fresh_install, &theme, fresh_t);
                                    ui.add_space(12.0);
                                    let btn_lbl = if fresh_t >= 0.5 {
                                        "Clean Install"
                                    } else if show_portable_copy {
                                        "Extract Portable"
                                    } else {
                                        "Install"
                                    };
                                    if shadcn_button(ui, btn_lbl, BtnStyle::Primary, &theme, text_fade, Vec2::new(440.0, 40.0)) {
                                        self.start_install();
                                    }
                                    ui.add_space(12.0);
                                    fresh_install_disclaimer_ui(ui, fresh_t);
                                }
                            }
                            SetupPhase::Installing { progress, .. } => {
                                ui.add_space(16.0);
                                let target_p = progress.load(Ordering::Acquire) as f32 / 100.0;
                                let anim_p = ctx.animate_value_with_time(
                                    Id::new("install_prog_anim"),
                                    target_p,
                                    0.24,
                                );
                                let (bar_rect, _) =
                                    ui.allocate_exact_size(Vec2::new(320.0, 8.0), Sense::hover());
                                ui.painter().rect_filled(
                                    bar_rect,
                                    Rounding::same(4.0),
                                    theme.surface_muted,
                                );
                                let fill_w = (bar_rect.width() * anim_p).max(8.0);
                                let fill_rect =
                                    Rect::from_min_size(bar_rect.left_top(), Vec2::new(fill_w, 8.0));
                                ui.painter()
                                    .rect_filled(fill_rect, Rounding::same(4.0), theme.accent);
                                ui.add_space(12.0);
                                let status = if target_p < 0.45 {
                                    "Preparing..."
                                } else if target_p < 0.82 {
                                    "Installing Rewind..."
                                } else {
                                    "Starting Rewind..."
                                };
                                ui.label(
                                    egui::RichText::new(status)
                                        .size(12.5)
                                        .color(TEXT_MUTED),
                                );
                            }
                            SetupPhase::Done { .. } => {
                                ui.add_space(10.0);
                                ui.label(
                                    egui::RichText::new("Installed. Opening Rewind...")
                                        .size(13.0)
                                        .color(EMERALD),
                                );
                                ui.add_space(6.0);
                                ui.label(
                                    egui::RichText::new("Rewind runs as a normal user app — no administrator rights needed.")
                                        .size(11.5)
                                        .color(TEXT_MUTED),
                                );
                                ui.add_space(14.0);
                                if shadcn_button(ui, "Done", BtnStyle::Primary, &theme, 1.0, Vec2::new(160.0, 38.0)) {
                                    ctx.send_viewport_cmd(ViewportCommand::Close);
                                }
                            }
                            SetupPhase::Error(err) => {
                                ui.label(
                                    egui::RichText::new(err)
                                        .size(12.0)
                                        .color(DESTRUCTIVE_HOVER),
                                );
                                ui.add_space(14.0);
                                let row_w = 136.0 + 10.0 + 160.0;
                                let row_rect = Rect::from_center_size(
                                    Pos2::new(
                                        ui.available_rect_before_wrap().center().x,
                                        ui.cursor().top() + 19.0,
                                    ),
                                    Vec2::new(row_w, 38.0),
                                );
                                let _ = ui.allocate_exact_size(Vec2::new(row_w, 38.0), Sense::hover());
                                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(row_rect), |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 10.0;
                                        if shadcn_button(ui, "Back", BtnStyle::Secondary, &theme, 1.0, Vec2::new(136.0, 38.0)) {
                                            self.phase = SetupPhase::Ready;
                                        }
                                        if shadcn_button(ui, "Try Again", BtnStyle::Primary, &theme, 1.0, Vec2::new(160.0, 38.0)) {
                                            self.start_install();
                                        }
                                    });
                                });
                            }
                        }
                    });
                });
            });
    }
}

struct ThemePalette {
    bg_base: Color32,
    card_bg: Color32,
    surface_muted: Color32,
    border_col: Color32,
    accent: Color32,
    accent_hover: Color32,
}

impl ThemePalette {
    fn lerped(t: f32) -> Self {
        Self {
            bg_base: BG_BASE,
            card_bg: CARD_BG,
            surface_muted: SURFACE_MUTED,
            border_col: BORDER_COL.lerp_to_gamma(Color32::from_rgb(68, 30, 34), t * 0.65),
            accent: ACCENT_BLUE.lerp_to_gamma(DESTRUCTIVE, t),
            accent_hover: ACCENT_BLUE_HOVER.lerp_to_gamma(DESTRUCTIVE_HOVER, t),
        }
    }
}

fn build_radial_glow_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let size = 160usize;
    let half = (size as f32 - 1.0) * 0.5;
    let mut pixels = vec![0u8; size * size * 4];
    for y in 0..size {
        for x in 0..size {
            let dx = (x as f32 - half) / half;
            let dy = (y as f32 - half) / half;
            let r = (dx * dx + dy * dy).sqrt();
            let falloff = if r >= 1.0 {
                0.0
            } else {
                let g = (-r * r * 5.2).exp();
                let edge = (1.0 - r).powf(1.6);
                (g * edge).clamp(0.0, 1.0)
            };
            let idx = (y * size + x) * 4;
            pixels[idx] = 255;
            pixels[idx + 1] = 255;
            pixels[idx + 2] = 255;
            pixels[idx + 3] = (falloff * 255.0).round() as u8;
        }
    }
    ctx.load_texture(
        "rewind_setup_glow",
        egui::ColorImage::from_rgba_unmultiplied([size, size], &pixels),
        egui::TextureOptions::LINEAR,
    )
}

#[derive(Clone, Copy)]
enum BtnStyle {
    Primary,
    Secondary,
}

fn shadcn_button(
    ui: &mut Ui,
    label: &str,
    style: BtnStyle,
    theme: &ThemePalette,
    text_alpha: f32,
    size: Vec2,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hover_t = ui.ctx().animate_bool_with_time(
        Id::new(("inst_btn_h", label)),
        resp.hovered(),
        0.12,
    );
    let (fill, fg, border, radius) = match style {
        BtnStyle::Primary => (
            theme.accent.lerp_to_gamma(theme.accent_hover, hover_t),
            TEXT_PRIMARY,
            Color32::TRANSPARENT,
            10.0,
        ),
        BtnStyle::Secondary => (
            theme.surface_muted.lerp_to_gamma(theme.border_col, hover_t),
            TEXT_PRIMARY,
            theme.border_col.lerp_to_gamma(Color32::from_rgb(100, 116, 139), hover_t),
            8.0,
        ),
    };
    let draw_rect = if resp.is_pointer_button_down_on() {
        rect.shrink(0.5)
    } else {
        rect
    };
    ui.painter().rect_filled(draw_rect, Rounding::same(radius), fill);
    if border != Color32::TRANSPARENT {
        ui.painter()
            .rect_stroke(draw_rect, Rounding::same(radius), Stroke::new(1.0_f32, border));
    }
    ui.painter().text(
        draw_rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(12.5),
        fg.linear_multiply(text_alpha),
    );
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    if let Ok(data) = fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe_ui".to_owned(), egui::FontData::from_owned(data));
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "segoe_ui".to_owned());
    }
    if let Ok(sym) = fs::read(r"C:\Windows\Fonts\seguisym.ttf") {
        fonts
            .font_data
            .insert("segoe_sym".to_owned(), egui::FontData::from_owned(sym));
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .push("segoe_sym".to_owned());
    }
    ctx.set_fonts(fonts);
}

fn apply_visuals(ctx: &egui::Context) {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = BG_BASE;
    visuals.window_fill = CARD_BG;
    visuals.extreme_bg_color = BG_BASE;
    ctx.set_visuals(visuals);
}

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const UNINSTALL_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Rewind";

fn reg_add(key: &str, name: &str, value: &str) {
    let _ = Command::new(rewind::win_ffi::system_exe("reg.exe"))
        .args(["add", key, "/v", name, "/t", "REG_SZ", "/d", value, "/f"])
        .creation_flags(0x0800_0000)
        .output();
}

fn reg_add_dword(key: &str, name: &str, value: u32) {
    let _ = Command::new(rewind::win_ffi::system_exe("reg.exe"))
        .args(["add", key, "/v", name, "/t", "REG_DWORD", "/d", &value.to_string(), "/f"])
        .creation_flags(0x0800_0000)
        .output();
}

fn fresh_install_checkbox_ui(
    ui: &mut Ui,
    fresh_install: &mut bool,
    theme: &ThemePalette,
    fresh_t: f32,
) {
    let row_w = 196.0;
    let (row_rect, resp) = ui.allocate_exact_size(Vec2::new(row_w, 22.0), Sense::click());
    let box_rect = Rect::from_min_size(
        Pos2::new(row_rect.left() + 4.0, row_rect.center().y - 8.0),
        Vec2::splat(16.0),
    );
    let hover_t = ui.ctx().animate_bool_with_time(
        Id::new("fresh_chk_h"),
        resp.hovered(),
        0.12,
    );
    let box_fill = theme.surface_muted.lerp_to_gamma(DESTRUCTIVE, fresh_t);
    ui.painter().rect_filled(box_rect, Rounding::same(5.0), box_fill);
    if fresh_t < 0.99 {
        ui.painter().rect_stroke(
            box_rect,
            Rounding::same(5.0),
            Stroke::new(
                1.0_f32,
                theme
                    .border_col
                    .lerp_to_gamma(Color32::from_rgb(100, 116, 139), hover_t)
                    .linear_multiply(1.0 - fresh_t),
            ),
        );
    }
    if fresh_t > 0.05 {
        let chk_col = Color32::from_rgba_unmultiplied(
            TEXT_PRIMARY.r(),
            TEXT_PRIMARY.g(),
            TEXT_PRIMARY.b(),
            (255.0 * fresh_t) as u8,
        );
        let p1 = box_rect.center() + Vec2::new(-3.5, 0.5);
        let p2 = box_rect.center() + Vec2::new(-0.8, 3.2);
        let p3 = box_rect.center() + Vec2::new(4.0, -2.8);
        ui.painter().line_segment([p1, p2], Stroke::new(1.8_f32, chk_col));
        ui.painter().line_segment([p2, p3], Stroke::new(1.8_f32, chk_col));
    }
    ui.painter().text(
        Pos2::new(box_rect.right() + 9.0, row_rect.center().y),
        egui::Align2::LEFT_CENTER,
        "Perform a clean (fresh) install",
        FontId::proportional(12.0),
        TEXT_MUTED.lerp_to_gamma(TEXT_PRIMARY, fresh_t.max(hover_t * 0.8)),
    );
    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        *fresh_install = !*fresh_install;
    }
}

const FRESH_INSTALL_DISCLAIMER: &str =
    "Resets app files, settings, and cache. Saved clips are kept.";

fn fresh_install_disclaimer_ui(ui: &mut Ui, fresh_t: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(440.0, 34.0), Sense::hover());
    if fresh_t <= 0.01 {
        return;
    }
    ui.painter().rect_filled(
        rect,
        Rounding::same(10.0),
        Color32::from_rgba_unmultiplied(127, 29, 29, (52.0 * fresh_t) as u8),
    );
    ui.painter().rect_stroke(
        rect,
        Rounding::same(10.0),
        Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(239, 68, 68, (105.0 * fresh_t) as u8),
        ),
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        FRESH_INSTALL_DISCLAIMER,
        FontId::proportional(11.5),
        Color32::from_rgba_unmultiplied(248, 113, 113, (255.0 * fresh_t) as u8),
    );
}

fn remove_shortcuts_and_registry() {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let _ = fs::remove_file(PathBuf::from(profile).join("Desktop").join("Rewind.lnk"));
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        let _ = fs::remove_dir_all(
            PathBuf::from(appdata)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
                .join("Rewind"),
        );
    }
    let _ = Command::new(rewind::win_ffi::system_exe("reg.exe"))
        .args(["delete", RUN_KEY, "/v", "RewindCaptureDaemon", "/f"])
        .creation_flags(0x0800_0000)
        .output();
    // Remove the legacy highest-privilege logon task left by older versions.
    // This is best-effort so uninstalling never requires administrator rights.
    let _ = rewind::win_ffi::remove_legacy_startup_task();
    let _ = Command::new(rewind::win_ffi::system_exe("reg.exe"))
        .args(["delete", UNINSTALL_KEY, "/f"])
        .creation_flags(0x0800_0000)
        .output();
}

const INSTALL_DIR_FILES: &[&str] = &[
    "rewind.exe",
    "rewind-daemon.exe",
    "rewind-snip.exe",
    "rewind.ico",
    "portable.flag",
    "Rewind-Uninstall.exe",
];

fn normalize_win_path(p: &Path) -> String {
    let resolved = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = resolved.to_string_lossy().replace('/', "\\");
    let stripped = s.strip_prefix(r"\\?\").unwrap_or(&s);
    let trimmed = if stripped.len() > 3 {
        stripped.trim_end_matches('\\')
    } else {
        stripped
    };
    trimmed.to_ascii_lowercase()
}

fn is_same_or_ancestor(ancestor: &str, child: &str) -> bool {
    if child == ancestor {
        return true;
    }
    if !child.starts_with(ancestor) {
        return false;
    }
    ancestor.ends_with('\\') || child.as_bytes().get(ancestor.len()) == Some(&b'\\')
}

fn is_strict_ancestor(ancestor: &str, child: &str) -> bool {
    child != ancestor && is_same_or_ancestor(ancestor, child)
}

fn remove_file_with_retry(path: &Path) -> std::io::Result<()> {
    let mut last_err = None;
    for attempt in 0..6 {
        clear_readonly(path);
        match fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                if attempt < 5 {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("remove file failed")))
}

fn remove_dir_with_retry(path: &Path) -> std::io::Result<()> {
    let mut last_err = None;
    for attempt in 0..6 {
        clear_readonly(path);
        match fs::remove_dir(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                if attempt < 5 {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("remove dir failed")))
}

fn is_reparse_point(p: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    match fs::symlink_metadata(p) {
        Ok(m) => m.file_type().is_symlink() || (m.file_attributes() & 0x0400) != 0,
        Err(_) => false,
    }
}

fn remove_reparse_point(path: &Path) -> std::io::Result<()> {
    match remove_dir_with_retry(path) {
        Ok(()) => Ok(()),
        Err(_) => remove_file_with_retry(path),
    }
}

const ERROR_TEXT_MAX_CHARS: usize = 400;

fn short_error(err: &str) -> String {
    let text = err.replace(WIPE_ERROR_PREFIX, "");
    let prefix = if text.len() < err.len() { WIPE_ERROR_PREFIX } else { "" };
    if text.chars().count() <= ERROR_TEXT_MAX_CHARS {
        return format!("{prefix}{text}");
    }
    let head: String = text.chars().take(ERROR_TEXT_MAX_CHARS).collect();
    format!("{prefix}{head}...")
}

const WIPE_ERROR_PREFIX: &str = "Could not remove old Rewind files: ";

fn is_user_video(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        ["mp4", "mkv", "mov", "webm", "avi", "gif", "spool"]
            .iter()
            .any(|known| e.eq_ignore_ascii_case(known))
    })
}

fn wipe_dir_contents_except(
    dir: &Path,
    keep_exe: Option<&str>,
    protected_dirs: &[String],
    remove_self_if_empty: bool,
) -> Result<bool, String> {
    if !dir.exists() && !is_reparse_point(dir) {
        return Ok(false);
    }
    let dir_norm = normalize_win_path(dir);
    if protected_dirs.iter().any(|p| is_same_or_ancestor(p, &dir_norm)) {
        return Ok(true);
    }
    if is_reparse_point(dir) {
        remove_reparse_point(dir)
            .map_err(|e| format!("Failed to remove link {}: {e}", dir.display()))?;
        return Ok(false);
    }
    let entries = fs::read_dir(dir)
        .map_err(|e| format!("Failed to read folder {}: {e}", dir.display()))?;
    let mut kept_any = false;
    let mut errors = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                errors.push(format!("{}: {e}", dir.display()));
                continue;
            }
        };
        let p = entry.path();
        let p_norm = normalize_win_path(&p);
        if keep_exe.is_some_and(|k| k == p_norm) {
            kept_any = true;
            continue;
        }
        if protected_dirs.iter().any(|prot| is_same_or_ancestor(prot, &p_norm)) {
            kept_any = true;
            continue;
        }
        let is_dir = fs::symlink_metadata(&p).map(|m| m.is_dir()).unwrap_or(false);
        if !is_dir && is_user_video(&p) {
            kept_any = true;
            continue;
        }
        if is_reparse_point(&p) {
            if let Err(e) = remove_reparse_point(&p) {
                errors.push(format!("{}: {e}", p.display()));
            }
            continue;
        }
        if is_dir {
            let keep_inside = keep_exe.is_some_and(|k| is_strict_ancestor(&p_norm, k));
            let prot_inside = protected_dirs
                .iter()
                .any(|prot| is_strict_ancestor(&p_norm, prot));
            match wipe_dir_contents_except(
                &p,
                if keep_inside { keep_exe } else { None },
                protected_dirs,
                !(keep_inside || prot_inside),
            ) {
                Ok(child_kept) => {
                    if child_kept || keep_inside || prot_inside {
                        kept_any = true;
                    }
                }
                Err(e) => errors.push(e),
            }
        } else if let Err(e) = remove_file_with_retry(&p) {
            errors.push(format!("{}: {e}", p.display()));
        }
    }
    if !errors.is_empty() {
        return Err(format!("{WIPE_ERROR_PREFIX}{}", errors.join("; ")));
    }
    if remove_self_if_empty && !kept_any {
        if let Err(e) = remove_dir_with_retry(dir) {
            return Err(format!("Could not remove folder {}: {e}", dir.display()));
        }
    }
    Ok(kept_any)
}

#[derive(Default, Debug, PartialEq, Eq)]
struct PreservedMediaFolders {
    clips_folder: Option<String>,
    snip_folder: Option<String>,
}

fn read_preserved_media_folders(dir: &Path) -> PreservedMediaFolders {
    let toml_cfg = fs::read_to_string(dir.join("config.toml"))
        .ok()
        .and_then(|raw| toml::from_str::<serde_json::Value>(&raw).ok());
    let json_cfg = fs::read_to_string(dir.join("config.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok());
    let default_clips = normalize_win_path(&rewind::config::default_clips_folder());
    let default_snips = normalize_win_path(&rewind::config::default_snip_folder());
    let cfg = toml_cfg.or(json_cfg).unwrap_or_default();
    let custom = |key: &str, default: &str| {
        let folder = cfg.get(key)?.as_str()?.trim();
        (!folder.is_empty() && normalize_win_path(Path::new(folder)) != default)
            .then(|| folder.to_owned())
    };
    PreservedMediaFolders {
        clips_folder: custom("clips_folder", &default_clips),
        snip_folder: custom("snip_folder", &default_snips),
    }
}

fn wipe_keeping_media_folders(
    target: &Path,
    prev_install_dirs: &[PathBuf],
    appdata_dirs: &[PathBuf],
    current_exe: Option<&Path>,
    active_data_dir: Option<&Path>,
) -> Result<Option<(PathBuf, Vec<PathBuf>)>, String> {
    let preserved = active_data_dir
        .map(read_preserved_media_folders)
        .unwrap_or_default();
    let wiped = wipe_existing_rewind_data_at(target, prev_install_dirs, appdata_dirs, current_exe);
    if let Some(dir) = active_data_dir.filter(|dir| !dir.join("config.toml").exists()) {
        write_preserved_media_folders(dir, &preserved)?;
    }
    wiped
}

fn write_preserved_media_folders(
    fresh_data_dir: &Path,
    preserved: &PreservedMediaFolders,
) -> Result<(), String> {
    if preserved.clips_folder.is_none() && preserved.snip_folder.is_none() {
        return Ok(());
    }
    let mut cfg = rewind::config::AppConfig::default();
    if let Some(clips) = &preserved.clips_folder {
        cfg.clips_folder = clips.clone();
    }
    if let Some(snips) = &preserved.snip_folder {
        cfg.snip_folder = snips.clone();
    }
    cfg.save_to_dir(fresh_data_dir)
        .map_err(|e| format!("Failed to preserve clips folder setting: {e}"))
}

fn read_configured_media_folders(dir: &Path) -> Vec<PathBuf> {
    let toml_cfg = fs::read_to_string(dir.join("config.toml"))
        .ok()
        .and_then(|raw| toml::from_str::<serde_json::Value>(&raw).ok());
    let json_cfg = fs::read_to_string(dir.join("config.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok());
    let mut folders = Vec::new();
    for cfg in [toml_cfg, json_cfg].into_iter().flatten() {
        for key in ["clips_folder", "snip_folder"] {
            let folder = cfg.get(key).and_then(|v| v.as_str()).unwrap_or("").trim();
            if !folder.is_empty() {
                folders.push(PathBuf::from(folder));
            }
        }
    }
    folders
}

fn collect_protected_media_dirs(data_dirs: &[PathBuf]) -> Vec<String> {
    let mut protected = Vec::new();
    let mut add = |p: PathBuf| {
        if !p.as_os_str().is_empty() {
            let norm = normalize_win_path(&p);
            if !protected.contains(&norm) {
                protected.push(norm);
            }
        }
    };
    add(rewind::config::default_clips_folder());
    add(rewind::config::default_snip_folder());
    for dir in data_dirs {
        for folder in read_configured_media_folders(dir) {
            add(folder);
        }
    }
    protected
}

fn remove_install_dir_files(
    dir: &Path,
    keep_exe: Option<&str>,
    protected_dirs: &[String],
    remove_dir_if_empty: bool,
) -> Result<bool, String> {
    if !dir.is_dir() {
        return Ok(false);
    }
    let data_dir = dir.join("data");
    let data_is_ours = dir.join("portable.flag").exists()
        || ["config.toml", "config.json", "clips.db"]
            .iter()
            .any(|name| data_dir.join(name).exists());
    let mut kept_self = false;
    let mut errors = Vec::new();
    for name in INSTALL_DIR_FILES {
        let p = dir.join(name);
        if !p.exists() && !is_reparse_point(&p) {
            continue;
        }
        let p_norm = normalize_win_path(&p);
        if keep_exe.is_some_and(|k| k == p_norm) {
            kept_self = true;
            continue;
        }
        if let Err(e) = remove_file_with_retry(&p) {
            errors.push(format!("{}: {e}", p.display()));
        }
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            let is_ico_tmp = entry
                .file_name()
                .to_str()
                .is_some_and(|n| n.starts_with("rewind.ico.tmp."));
            if is_ico_tmp {
                if let Err(e) = remove_file_with_retry(&p) {
                    errors.push(format!("{}: {e}", p.display()));
                }
            }
        }
    }
    if data_is_ours && (data_dir.exists() || is_reparse_point(&data_dir)) {
        let data_norm = normalize_win_path(&data_dir);
        let keep_inside = keep_exe.is_some_and(|k| is_same_or_ancestor(&data_norm, k));
        if let Err(e) = wipe_dir_contents_except(
            &data_dir,
            if keep_inside { keep_exe } else { None },
            protected_dirs,
            !keep_inside,
        ) {
            errors.push(e);
        } else if keep_inside {
            kept_self = true;
        }
    }
    if !errors.is_empty() {
        return Err(format!("{WIPE_ERROR_PREFIX}{}", errors.join("; ")));
    }
    if remove_dir_if_empty && !kept_self {
        let is_empty = fs::read_dir(dir)
            .map(|mut it| it.next().is_none())
            .unwrap_or(false);
        if is_empty {
            let _ = remove_dir_with_retry(dir);
        }
    }
    Ok(kept_self)
}

fn existing_install_dirs_for_cleanup(target: &Path) -> Vec<PathBuf> {
    let target_norm = normalize_win_path(target);
    let mut dirs = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if !p.join("rewind.exe").exists() && !p.join("Rewind-Uninstall.exe").exists() {
            return;
        }
        let norm = normalize_win_path(&p);
        if norm != target_norm && !dirs.iter().any(|d: &PathBuf| normalize_win_path(d) == norm) {
            dirs.push(p);
        }
    };
    for dir in recorded_install_dirs() {
        push_unique(dir);
    }
    dirs
}

fn parent_dirs_up_to(exe: &Path, stop_dir: &Path, include_stop: bool) -> Vec<PathBuf> {
    let stop_norm = normalize_win_path(stop_dir);
    let mut dirs = Vec::new();
    let mut cur = exe.parent();
    while let Some(parent) = cur {
        let is_stop = normalize_win_path(parent) == stop_norm;
        if is_stop && !include_stop {
            break;
        }
        dirs.push(parent.to_path_buf());
        if is_stop {
            break;
        }
        cur = parent.parent();
    }
    dirs
}

fn rewind_appdata_dirs(install_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let install_norms: Vec<String> = install_dirs
        .iter()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| normalize_win_path(p))
        .collect();
    let mut push_if_safe = |p: PathBuf| {
        let norm = normalize_win_path(&p);
        if install_norms
            .iter()
            .any(|inst| is_same_or_ancestor(&norm, inst))
        {
            return;
        }
        if !dirs.iter().any(|d: &PathBuf| normalize_win_path(d) == norm) {
            dirs.push(p);
        }
    };
    if let Some(appdata) = std::env::var_os("APPDATA") {
        push_if_safe(PathBuf::from(appdata).join("Rewind"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        push_if_safe(PathBuf::from(local).join("Rewind"));
    }
    dirs
}

fn wipe_existing_rewind_data_at(
    target: &Path,
    prev_install_dirs: &[PathBuf],
    appdata_dirs: &[PathBuf],
    current_exe: Option<&Path>,
) -> Result<Option<(PathBuf, Vec<PathBuf>)>, String> {
    let keep_norm = current_exe.map(normalize_win_path);
    let keep_ref = keep_norm.as_deref();

    let mut data_dirs = vec![target.join("data")];
    for prev in prev_install_dirs {
        data_dirs.push(prev.join("data"));
    }
    for app in appdata_dirs {
        data_dirs.push(app.clone());
    }
    let protected_dirs = collect_protected_media_dirs(&data_dirs);

    let mut deferred_dirs = Vec::new();
    let target_data = target.join("data");
    let target_data_norm = normalize_win_path(&target_data);
    remove_install_dir_files(target, keep_ref, &protected_dirs, false)?;
    if let (Some(exe), Some(k)) = (current_exe, keep_ref) {
        if is_strict_ancestor(&target_data_norm, k) {
            deferred_dirs.extend(parent_dirs_up_to(exe, &target_data, false));
        }
    }
    for prev in prev_install_dirs {
        let kept_in_prev = remove_install_dir_files(prev, keep_ref, &protected_dirs, true)?;
        if kept_in_prev {
            if let Some(exe) = current_exe {
                deferred_dirs.extend(parent_dirs_up_to(exe, prev, true));
            }
        }
    }

    for app in appdata_dirs {
        if app.exists() || is_reparse_point(app) {
            let app_norm = normalize_win_path(app);
            let self_in_app = keep_ref.is_some_and(|k| is_strict_ancestor(&app_norm, k));
            wipe_dir_contents_except(
                app,
                if self_in_app { keep_ref } else { None },
                &protected_dirs,
                !self_in_app,
            )?;
            if self_in_app {
                if let Some(exe) = current_exe {
                    deferred_dirs.extend(parent_dirs_up_to(exe, app, false));
                }
            }
        }
    }

    let deferred_self = if !deferred_dirs.is_empty() {
        current_exe.map(|exe| (exe.to_path_buf(), deferred_dirs))
    } else {
        None
    };

    Ok(deferred_self)
}

fn schedule_self_cleanup(exe: &Path, empty_dirs: &[PathBuf]) {
    let pid = std::process::id();
    let escaped_exe = exe.to_string_lossy().replace('\'', "''");
    let escaped_dirs: Vec<String> = empty_dirs
        .iter()
        .map(|d| format!("'{}'", d.to_string_lossy().replace('\'', "''")))
        .collect();
    let dir_array = escaped_dirs.join(",");
    let ps = format!(
        "Wait-Process -Id {pid} -ErrorAction SilentlyContinue;for($i=0;$i -lt 30;$i++){{if(-not (Test-Path -LiteralPath '{escaped_exe}')){{break}};Remove-Item -LiteralPath '{escaped_exe}' -Force -ErrorAction SilentlyContinue;if(Test-Path -LiteralPath '{escaped_exe}'){{Start-Sleep -Milliseconds 200}}}};foreach($d in @({dir_array})){{if((Test-Path -LiteralPath $d) -and ((Get-ChildItem -LiteralPath $d -Force -ErrorAction SilentlyContinue | Measure-Object).Count -eq 0)){{Remove-Item -LiteralPath $d -Force -ErrorAction SilentlyContinue}}}}"
    );
    let _ = Command::new(rewind::win_ffi::system_exe("WindowsPowerShell\\v1.0\\powershell.exe"))
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
        .current_dir(std::env::temp_dir())
        .creation_flags(0x0800_0000)
        .spawn();
}

fn uninstall_rewind_at(
    install_dirs: &[PathBuf],
    appdata_dirs: &[PathBuf],
    current_exe: Option<&Path>,
) -> Vec<PathBuf> {
    let keep_norm = current_exe.map(normalize_win_path);
    let keep_ref = keep_norm.as_deref();

    let mut data_dirs: Vec<PathBuf> = install_dirs.iter().map(|d| d.join("data")).collect();
    for app in appdata_dirs {
        data_dirs.push(app.clone());
    }
    let protected_dirs = collect_protected_media_dirs(&data_dirs);

    let mut empty_dirs = Vec::new();
    for dir in install_dirs {
        let kept_self =
            remove_install_dir_files(dir, keep_ref, &protected_dirs, true).unwrap_or_else(|_| {
                keep_ref.is_some_and(|k| is_strict_ancestor(&normalize_win_path(dir), k))
            });
        if kept_self {
            if let Some(exe) = current_exe {
                empty_dirs.extend(parent_dirs_up_to(exe, dir, true));
            }
        }
    }

    for app in appdata_dirs {
        if app.exists() || is_reparse_point(app) {
            let app_norm = normalize_win_path(app);
            let self_in_app = keep_ref.is_some_and(|k| is_strict_ancestor(&app_norm, k));
            let _ = wipe_dir_contents_except(
                app,
                if self_in_app { keep_ref } else { None },
                &protected_dirs,
                !self_in_app,
            );
            if self_in_app {
                if let Some(exe) = current_exe {
                    empty_dirs.extend(parent_dirs_up_to(exe, app, true));
                }
            }
        }
    }

    empty_dirs
}

fn run_uninstall() {
    let _ = stop_all_rewind_processes(true);
    let current_exe = std::env::current_exe().ok();
    let mut install_dirs = Vec::new();
    let mut push_unique = |p: PathBuf| {
        let norm = normalize_win_path(&p);
        if !install_dirs.iter().any(|d: &PathBuf| normalize_win_path(d) == norm) {
            install_dirs.push(p);
        }
    };
    if let Some((d, _)) = detect_existing_install() {
        push_unique(PathBuf::from(d));
    }
    if let Some(dir) = current_exe
        .as_ref()
        .and_then(|p| p.parent())
        .filter(|d| d.join("rewind.exe").exists() || d.join("Rewind-Uninstall.exe").exists())
    {
        push_unique(dir.to_path_buf());
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let candidate = PathBuf::from(local).join("Programs").join("Rewind");
        if candidate.join("rewind.exe").exists() || candidate.join("Rewind-Uninstall.exe").exists() {
            push_unique(candidate);
        }
    }
    remove_shortcuts_and_registry();
    let _ = rewind::win_ffi::set_win_shift_s_disabled(false);
    let appdata_dirs = rewind_appdata_dirs(&install_dirs);
    let empty_dirs = uninstall_rewind_at(&install_dirs, &appdata_dirs, current_exe.as_deref());
    if !empty_dirs.is_empty() {
        if let Some(exe) = current_exe {
            schedule_self_cleanup(&exe, &empty_dirs);
        }
    }
}

fn may_try_dx12(marker: &Path) -> bool {
    if fs::remove_file(marker).is_ok() {
        return false;
    }
    let _ = fs::write(marker, "");
    true
}

fn run_setup_window(
    viewport: egui::ViewportBuilder,
    pending_self_cleanup: Arc<Mutex<Option<(PathBuf, Vec<PathBuf>)>>>,
) -> eframe::Result<()> {
    let force_glow = std::env::var("REWIND_RENDERER")
        .is_ok_and(|v| v.eq_ignore_ascii_case("glow") || v.eq_ignore_ascii_case("opengl"));
    let marker = std::env::temp_dir().join("rewind_setup_dx12_running");
    if !force_glow && may_try_dx12(&marker) {
        let mut wgpu_options = eframe::egui_wgpu::WgpuConfiguration {
            supported_backends: eframe::wgpu::Backends::DX12,
            present_mode: eframe::wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: Some(2),
            power_preference: eframe::wgpu::PowerPreference::LowPower,
            on_surface_error: Arc::new(|err| match err {
                eframe::wgpu::SurfaceError::Outdated | eframe::wgpu::SurfaceError::Lost => {
                    eframe::egui_wgpu::SurfaceErrorAction::RecreateSurface
                }
                _ => eframe::egui_wgpu::SurfaceErrorAction::SkipFrame,
            }),
            ..Default::default()
        };
        wgpu_options.device_descriptor = Arc::new(|adapter| {
            let max_tex = adapter.limits().max_texture_dimension_2d.min(8192);
            eframe::wgpu::DeviceDescriptor {
                label: Some("rewind_setup_wgpu_device"),
                required_features: eframe::wgpu::Features::default(),
                required_limits: eframe::wgpu::Limits {
                    max_texture_dimension_2d: max_tex,
                    ..eframe::wgpu::Limits::default()
                },
                memory_hints: eframe::wgpu::MemoryHints::MemoryUsage,
            }
        });
        let options = eframe::NativeOptions {
            renderer: eframe::Renderer::Wgpu,
            viewport: viewport.clone(),
            wgpu_options,
            ..Default::default()
        };
        let started = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let started_cb = Arc::clone(&started);
        let cleanup_dx12 = Arc::clone(&pending_self_cleanup);
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            eframe::run_native(
                "Rewind",
                options,
                Box::new(move |cc| {
                    if cc.wgpu_render_state.as_ref().is_some_and(|rs| {
                        rs.adapter.get_info().device_type == eframe::wgpu::DeviceType::Cpu
                    }) {
                        return Err("software wgpu adapter rejected".into());
                    }
                    let app = InstallerApp::new(cc, Arc::clone(&cleanup_dx12));
                    started_cb.store(true, Ordering::Release);
                    Ok(Box::new(app))
                }),
            )
        }));
        let _ = fs::remove_file(&marker);
        match res {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(err)) if started.load(Ordering::Acquire) => return Err(err),
            Ok(Err(_)) | Err(_) => {}
        }
    }
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "Rewind",
        options,
        Box::new(move |cc| Ok(Box::new(InstallerApp::new(cc, Arc::clone(&pending_self_cleanup))))),
    )
}

fn main() -> eframe::Result<()> {
    rewind::win_ffi::harden_dll_search_order_gpu_safe();
    if std::env::args().any(|a| a == "--uninstall") {
        run_uninstall();
        return Ok(());
    }
    let pending_self_cleanup: Arc<Mutex<Option<(PathBuf, Vec<PathBuf>)>>> =
        Arc::new(Mutex::new(None));
    if std::env::args().any(|a| matches!(a.as_str(), "--silent" | "--quiet" | "/S" | "/s")) {
        let (dir, portable) = default_install_target();
        let progress = AtomicU32::new(0);
        if perform_install(&dir, portable, false, &progress, false, &pending_self_cleanup).is_err() {
            std::process::exit(1);
        }
        return Ok(());
    }
    let icon_rgba =
        rewind::app_icon::render_icon_rgba(rewind::config::AccentColor::Blue.color(), 256);
    let viewport = egui::ViewportBuilder::default()
        .with_title("Rewind Setup")
        .with_inner_size([520.0, 500.0])
        .with_resizable(false)
        .with_decorations(false)
        .with_transparent(false)
        .with_icon(std::sync::Arc::new(egui::IconData {
            rgba: icon_rgba,
            width: 256,
            height: 256,
        }));
    let res = run_setup_window(viewport, Arc::clone(&pending_self_cleanup));
    if let Ok(mut guard) = pending_self_cleanup.lock() {
        if let Some((exe, dirs)) = guard.take() {
            schedule_self_cleanup(&exe, &dirs);
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn fresh_temp_dir(label: &str) -> PathBuf {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "rewind_installer_test_{label}_{}_{}",
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn setup_never_kills_a_daemon_that_may_be_recording() {
        let list = |names: &[&str]| -> Vec<(u32, String)> {
            names.iter().enumerate().map(|(i, name)| (i as u32 + 1, (*name).to_owned())).collect()
        };
        let run = |accepted, allow_force, names: &[&str]| {
            let running = std::cell::RefCell::new(list(names));
            let forced = std::cell::RefCell::new(Vec::new());
            let waits = std::cell::RefCell::new(Vec::new());
            let left = stop_running(
                accepted,
                allow_force,
                &|ms, only_daemon| {
                    waits.borrow_mut().push((ms, only_daemon));
                    running.borrow().clone()
                },
                &|include_daemon| {
                    forced.borrow_mut().push(include_daemon);
                    running.borrow_mut().retain(|p| !include_daemon && has_daemon(std::slice::from_ref(p)));
                },
            );
            (left, forced.into_inner(), waits.into_inner())
        };
        let both = ["rewind.exe", "Rewind-Daemon.exe"];
        for accepted in [false, true] {
            let (left, forced, waits) = run(accepted, false, &both);
            assert_eq!((left, forced), (list(&both), vec![]), "accepted: {accepted}");
            assert_eq!(waits.contains(&(150_000, true)), accepted, "a recording gets time to be saved");
        }
        assert_eq!(run(true, false, &["rewind.exe", "rewind-snip.exe"]).1, [false]);
        let (left, forced, _) = run(false, true, &both);
        assert_eq!((left, forced), (vec![], vec![true]), "uninstall may still force it");
        assert!(run(false, false, &[]).0.is_empty());
    }

    #[test]
    fn a_daemon_run_as_administrator_is_named_when_it_cannot_be_closed() {
        let running = [
            (10, "rewind-daemon.exe".to_owned()),
            (11, "Rewind.exe".to_owned()),
            (12, "rewind.exe".to_owned()),
        ];
        let plain = still_running_message(&running, &[]);
        assert_eq!(plain, "Rewind is still running (rewind-daemon.exe, rewind.exe). Close it first and try again.");
        assert_eq!(still_running_message(&running, &[99]), plain);
        let elevated = still_running_message(&running, &[10]);
        assert!(elevated.starts_with("rewind-daemon.exe is running as Administrator"), "{elevated}");
        assert!(runs_as_admin(4), "the System process");
        assert!(!runs_as_admin(u32::MAX - 3), "a process that does not exist");
        assert!(elevated.contains("tray icon") && elevated.contains("run Setup as Administrator"), "{elevated}");
    }

    #[test]
    fn a_dx12_crash_makes_the_next_start_use_opengl_once() {
        let dir = fresh_temp_dir("dx12_marker");
        let marker = dir.join("running");
        assert!(may_try_dx12(&marker));
        assert!(!may_try_dx12(&marker), "the marker of a crashed start was ignored");
        assert!(may_try_dx12(&marker), "OpenGL must not become permanent");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_second_window_shows_the_install_that_is_still_running() {
        assert!(matches!(opening_phase(), SetupPhase::Ready));
        let progress = Arc::new(AtomicU32::new(40));
        *RUNNING_INSTALL.lock().unwrap() = Some((Arc::clone(&progress), Arc::new(Mutex::new(None))));
        let SetupPhase::Installing { progress: shown, .. } = opening_phase() else {
            panic!("the second window offered to install again");
        };
        assert!(Arc::ptr_eq(&shown, &progress));
        *RUNNING_INSTALL.lock().unwrap() = None;
    }

    #[test]
    fn clean_install_never_deletes_saved_clips_in_any_folder() {
        let root = fresh_temp_dir("keep_clips");
        let target = root.join("install");
        let appdata = root.join("appdata_rewind");
        let custom_clips = root.join("custom_clips");
        let nested_clips = appdata.join("my_clips");
        fs::create_dir_all(&target).unwrap();
        fs::create_dir_all(&appdata).unwrap();
        fs::create_dir_all(custom_clips.join("Valorant")).unwrap();
        fs::create_dir_all(&nested_clips).unwrap();

        let clip_a = custom_clips.join("Valorant").join("ace.mp4");
        let clip_b = nested_clips.join("clutch.mp4");
        fs::write(&clip_a, b"precious_clip_a").unwrap();
        fs::write(&clip_b, b"precious_clip_b").unwrap();

        let cfg = rewind::config::AppConfig {
            clips_folder: custom_clips.to_string_lossy().into_owned(),
            ..Default::default()
        };
        cfg.save_to_dir(&appdata).unwrap();
        fs::write(appdata.join("clips.db"), b"db").unwrap();
        fs::write(appdata.join("rewind.log"), b"log").unwrap();

        let data_dir = target.join("data");
        fs::create_dir_all(&data_dir).unwrap();
        let portable_cfg = rewind::config::AppConfig {
            clips_folder: nested_clips.to_string_lossy().into_owned(),
            ..Default::default()
        };
        portable_cfg.save_to_dir(&data_dir).unwrap();

        let res = wipe_existing_rewind_data_at(&target, &[], std::slice::from_ref(&appdata), None);
        assert!(res.is_ok(), "unexpected wipe error: {res:?}");
        assert_eq!(fs::read(&clip_a).unwrap(), b"precious_clip_a");
        assert_eq!(fs::read(&clip_b).unwrap(), b"precious_clip_b");
        assert!(!appdata.join("config.toml").exists());
        assert!(!appdata.join("clips.db").exists());
        assert!(!appdata.join("rewind.log").exists());
        assert!(!data_dir.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn clean_install_wipes_all_app_data_readonly_files_and_previous_install_dir() {
        let root = fresh_temp_dir("full_wipe");
        let target = root.join("install_new");
        let prev = root.join("install_old");
        let appdata = root.join("appdata_rewind");
        fs::create_dir_all(target.join("data")).unwrap();
        fs::create_dir_all(prev.join("data")).unwrap();
        fs::create_dir_all(appdata.join("game_icons")).unwrap();
        fs::create_dir_all(appdata.join("game_covers")).unwrap();
        fs::create_dir_all(appdata.join("exports")).unwrap();
        fs::create_dir_all(appdata.join("kws")).unwrap();
        fs::create_dir_all(appdata.join("updates")).unwrap();

        for name in INSTALL_DIR_FILES {
            fs::write(target.join(name), b"bin").unwrap();
        }
        fs::write(target.join("rewind.ico.tmp.123.ThreadId1"), b"tmp").unwrap();
        fs::write(target.join("keep_user_file.txt"), b"keep").unwrap();
        fs::write(target.join("data").join("config.toml"), b"old").unwrap();

        fs::write(prev.join("rewind.exe"), b"oldbin").unwrap();
        fs::write(prev.join("data").join("clips.db"), b"olddb").unwrap();

        let ro_cfg = appdata.join("config.toml");
        fs::write(&ro_cfg, b"readonly_cfg").unwrap();
        let mut perms = fs::metadata(&ro_cfg).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&ro_cfg, perms).unwrap();

        fs::write(appdata.join("clips.db"), b"db").unwrap();
        fs::write(appdata.join("clips.db-wal"), b"wal").unwrap();
        fs::write(appdata.join(".dx12_starting"), b"2.0.2 2").unwrap();
        fs::write(appdata.join("game_icons").join("val.png"), b"png").unwrap();
        fs::write(appdata.join("game_covers").join("val.png"), b"png").unwrap();
        fs::write(appdata.join("exports").join("out.mp4"), b"exp").unwrap();
        fs::write(appdata.join("kws").join("model.bin"), b"kws").unwrap();
        fs::write(appdata.join("updates").join("Rewind-Setup-2.0.1-1.exe"), b"old").unwrap();

        let legacy_local = root.join("local_appdata_rewind");
        fs::create_dir_all(legacy_local.join("kws")).unwrap();
        fs::write(legacy_local.join("config.toml"), b"legacy").unwrap();
        fs::write(legacy_local.join("kws").join("old.bin"), b"old").unwrap();

        let deferred = wipe_existing_rewind_data_at(
            &target,
            std::slice::from_ref(&prev),
            &[appdata.clone(), legacy_local.clone()],
            None,
        )
        .unwrap();
        assert!(deferred.is_none());
        for name in INSTALL_DIR_FILES {
            assert!(!target.join(name).exists(), "{name} should be removed");
        }
        assert!(!target.join("rewind.ico.tmp.123.ThreadId1").exists());
        assert!(!target.join("data").exists());
        assert!(target.join("keep_user_file.txt").exists());
        assert!(!prev.exists(), "empty previous install dir should be removed");
        let left: Vec<_> = fs::read_dir(&appdata).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, ["exports"], "only exported videos stay");
        assert!(appdata.join("exports").join("out.mp4").exists());
        assert!(!legacy_local.exists(), "legacy local appdata dir should be removed");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn clean_install_from_updates_dir_wipes_everything_except_running_exe() {
        let root = fresh_temp_dir("from_updates");
        let target = root.join("install");
        let appdata = root.join("appdata_rewind");
        let updates = appdata.join("updates");
        fs::create_dir_all(&target).unwrap();
        fs::create_dir_all(&updates).unwrap();
        fs::create_dir_all(appdata.join("kws")).unwrap();

        let self_exe = updates.join("Rewind-Setup-2.0.3-99.exe");
        let old_exe = updates.join("Rewind-Setup-2.0.2-11.exe");
        fs::write(&self_exe, b"running").unwrap();
        fs::write(&old_exe, b"stale").unwrap();
        fs::write(appdata.join("config.toml"), b"cfg").unwrap();
        fs::write(appdata.join("clips.db"), b"db").unwrap();
        fs::write(appdata.join("kws").join("m.bin"), b"m").unwrap();
        fs::write(target.join("rewind.exe"), b"old_ui").unwrap();

        let deferred = wipe_existing_rewind_data_at(
            &target,
            &[],
            std::slice::from_ref(&appdata),
            Some(&self_exe),
        )
        .unwrap();
        let (cleanup_exe, cleanup_dirs) = deferred.expect("should schedule self cleanup");
        assert_eq!(normalize_win_path(&cleanup_exe), normalize_win_path(&self_exe));
        assert_eq!(cleanup_dirs.len(), 1);
        assert_eq!(normalize_win_path(&cleanup_dirs[0]), normalize_win_path(&updates));
        assert!(self_exe.exists());
        assert!(!old_exe.exists());
        assert!(!appdata.join("config.toml").exists());
        assert!(!appdata.join("clips.db").exists());
        assert!(!appdata.join("kws").exists());
        assert!(!target.join("rewind.exe").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn wipe_removes_junction_without_deleting_external_target() {
        let root = fresh_temp_dir("junction");
        let appdata = root.join("appdata_rewind");
        let external = root.join("external_clips");
        fs::create_dir_all(&appdata).unwrap();
        fs::create_dir_all(&external).unwrap();
        let precious = external.join("precious.mp4");
        fs::write(&precious, b"do_not_delete").unwrap();

        let link = appdata.join("linked_clips");
        let status = Command::new(rewind::win_ffi::system_exe("cmd.exe"))
            .args([
                "/C",
                "mklink",
                "/J",
                &link.to_string_lossy(),
                &external.to_string_lossy(),
            ])
            .creation_flags(0x0800_0000)
            .status()
            .unwrap();
        assert!(status.success(), "mklink /J failed");

        let res = wipe_existing_rewind_data_at(
            &root.join("install"),
            &[],
            std::slice::from_ref(&appdata),
            None,
        );
        assert!(res.is_ok(), "wipe failed: {res:?}");
        assert!(!appdata.exists());
        assert_eq!(fs::read(&precious).unwrap(), b"do_not_delete");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn uninstall_wipes_appdata_and_install_files_without_touching_clips() {
        let root = fresh_temp_dir("uninstall");
        let install = root.join("install");
        let appdata = root.join("appdata_rewind");
        let clips = root.join("clips");
        fs::create_dir_all(&install).unwrap();
        fs::create_dir_all(appdata.join("game_icons")).unwrap();
        fs::create_dir_all(&clips).unwrap();

        for name in INSTALL_DIR_FILES {
            fs::write(install.join(name), b"bin").unwrap();
        }
        let uninstaller = install.join("Rewind-Uninstall.exe");
        let clip_file = clips.join("highlight.mp4");
        fs::write(&clip_file, b"keep_clip").unwrap();
        let cfg = rewind::config::AppConfig {
            clips_folder: clips.to_string_lossy().into_owned(),
            ..Default::default()
        };
        cfg.save_to_dir(&appdata).unwrap();
        fs::write(appdata.join("clips.db"), b"db").unwrap();
        fs::write(appdata.join("game_icons").join("g.png"), b"icon").unwrap();

        let empty_dirs = uninstall_rewind_at(
            std::slice::from_ref(&install),
            std::slice::from_ref(&appdata),
            Some(&uninstaller),
        );
        assert_eq!(empty_dirs.len(), 1);
        assert_eq!(normalize_win_path(&empty_dirs[0]), normalize_win_path(&install));
        assert!(uninstaller.exists(), "running uninstaller waits for self-cleanup");
        assert!(!install.join("rewind.exe").exists());
        assert!(!install.join("rewind-daemon.exe").exists());
        assert!(!install.join("rewind-snip.exe").exists());
        assert!(!appdata.exists(), "uninstall must remove %APPDATA%\\Rewind");
        assert_eq!(fs::read(&clip_file).unwrap(), b"keep_clip");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn wipe_reports_error_when_app_file_is_locked() {
        use std::os::windows::fs::OpenOptionsExt;

        let root = fresh_temp_dir("locked");
        let target = root.join("install");
        let appdata = root.join("appdata_rewind");
        fs::create_dir_all(&target).unwrap();
        fs::create_dir_all(&appdata).unwrap();
        let locked_path = appdata.join("clips.db");
        let _lock = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .share_mode(0)
            .open(&locked_path)
            .unwrap();

        let err = wipe_existing_rewind_data_at(
            &target,
            &[],
            std::slice::from_ref(&appdata),
            None,
        )
            .expect_err("locked file must return an error instead of silent success");
        assert!(err.contains("clips.db"), "error should identify locked file: {err}");

        drop(_lock);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn clean_install_wipes_corrupt_config_without_creating_backup_or_locking_log() {
        let root = fresh_temp_dir("corrupt_cfg");
        let target = root.join("install");
        let appdata = root.join("appdata_rewind");
        fs::create_dir_all(&target).unwrap();
        fs::create_dir_all(&appdata).unwrap();
        fs::write(appdata.join("config.toml"), b"{{{not valid toml").unwrap();
        fs::write(appdata.join("rewind.log"), b"old_log").unwrap();

        let res = wipe_existing_rewind_data_at(&target, &[], std::slice::from_ref(&appdata), None);
        assert!(res.is_ok(), "corrupt config wipe failed: {res:?}");
        assert!(!appdata.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn clean_install_disclaimer_confirms_clips_are_kept() {
        let lower = FRESH_INSTALL_DISCLAIMER.to_ascii_lowercase();
        assert!(!lower.contains("clips will be wiped"));
        assert!(lower.contains("saved clips are kept"));
    }

    #[test]
    fn clean_install_and_uninstall_keep_exported_videos() {
        for uninstall in [false, true] {
            let root = fresh_temp_dir("exports");
            let install = root.join("install");
            let appdata = root.join("appdata_rewind");
            fs::create_dir_all(&install).unwrap();
            for sub in ["exports", "discord_exports", "game_icons"] {
                fs::create_dir_all(appdata.join(sub)).unwrap();
            }
            let export = appdata.join("exports").join("ace_discord.mp4");
            let old_export = appdata.join("discord_exports").join("old_discord.MP4");
            fs::write(&export, b"export").unwrap();
            fs::write(&old_export, b"old_export").unwrap();
            fs::write(appdata.join("clips.db"), b"db").unwrap();
            fs::write(appdata.join("game_icons").join("g.png"), b"icon").unwrap();

            let apps = std::slice::from_ref(&appdata);
            if uninstall {
                uninstall_rewind_at(std::slice::from_ref(&install), apps, None);
            } else {
                wipe_existing_rewind_data_at(&install, &[], apps, None).unwrap();
            }
            assert_eq!(fs::read(&export).unwrap(), b"export", "uninstall={uninstall}");
            assert_eq!(fs::read(&old_export).unwrap(), b"old_export", "uninstall={uninstall}");
            assert!(!appdata.join("clips.db").exists());
            assert!(!appdata.join("game_icons").exists());
            let _ = fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn a_broken_config_or_an_older_clips_folder_never_costs_a_clip() {
        let root = fresh_temp_dir("broken_cfg_clips");
        let install = root.join("install");
        let appdata = root.join("appdata_rewind");
        let portable_clips = install.join("data").join("clips").join("Valorant");
        let old_clips = appdata.join("OldClips");
        fs::create_dir_all(&portable_clips).unwrap();
        fs::create_dir_all(&old_clips).unwrap();
        fs::write(install.join("portable.flag"), b"portable\n").unwrap();
        fs::write(install.join("data").join("config.toml"), b"{{{not toml").unwrap();
        fs::write(install.join("data").join("clips.db"), b"db").unwrap();
        let mut clips = Vec::new();
        for (dir, name) in [
            (&portable_clips, "ace.mp4"),
            (&portable_clips, "ace.mkv"),
            (&portable_clips, "live.spool"),
            (&old_clips, "old.mp4"),
            (&old_clips, "old.gif"),
        ] {
            let p = dir.join(name);
            fs::write(&p, b"clip").unwrap();
            clips.push(p);
        }

        wipe_existing_rewind_data_at(&install, &[], std::slice::from_ref(&appdata), None).unwrap();
        for clip in &clips {
            assert!(clip.exists(), "{} was deleted", clip.display());
        }
        assert!(!install.join("data").join("config.toml").exists());
        assert!(!install.join("data").join("clips.db").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn clean_install_keeps_screenshots_in_a_custom_folder() {
        let root = fresh_temp_dir("snips");
        let install = root.join("install");
        let appdata = root.join("appdata_rewind");
        let snips = appdata.join("Screenshots");
        fs::create_dir_all(&install).unwrap();
        fs::create_dir_all(&snips).unwrap();
        fs::write(snips.join("snip.png"), b"png").unwrap();
        let cfg = rewind::config::AppConfig {
            clips_folder: root.join("clips").to_string_lossy().into_owned(),
            snip_folder: snips.to_string_lossy().into_owned(),
            ..Default::default()
        };
        cfg.save_to_dir(&appdata).unwrap();

        wipe_existing_rewind_data_at(&install, &[], std::slice::from_ref(&appdata), None).unwrap();
        assert!(snips.join("snip.png").exists());
        assert!(!appdata.join("config.toml").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_data_folder_that_is_not_ours_is_left_alone() {
        let root = fresh_temp_dir("foreign_data");
        let other = root.join("data").join("thesis.docx");
        fs::create_dir_all(root.join("data")).unwrap();
        fs::write(&other, b"thesis").unwrap();

        wipe_existing_rewind_data_at(&root, &[], &[], None).unwrap();
        assert!(other.exists(), "clean install deleted a foreign data folder");
        uninstall_rewind_at(std::slice::from_ref(&root), &[], None);
        assert!(other.exists(), "uninstall deleted a foreign data folder");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn uninstaller_still_removes_itself_when_a_file_is_locked() {
        use std::os::windows::fs::OpenOptionsExt;

        let root = fresh_temp_dir("uninstall_locked");
        let install = root.join("install");
        fs::create_dir_all(&install).unwrap();
        let uninstaller = install.join("Rewind-Uninstall.exe");
        fs::write(&uninstaller, b"me").unwrap();
        let lock = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .share_mode(0)
            .open(install.join("rewind.exe"))
            .unwrap();

        let dirs = uninstall_rewind_at(std::slice::from_ref(&install), &[], Some(&uninstaller));
        drop(lock);
        assert_eq!(dirs.len(), 1, "the uninstaller would stay behind");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_long_error_stays_short_enough_for_the_window() {
        let one = |i: usize| format!("C:\\Users\\Someone\\AppData\\Roaming\\Rewind\\game_icons\\{i}.png: in use");
        let nested = format!(
            "{WIPE_ERROR_PREFIX}{WIPE_ERROR_PREFIX}{}",
            (0..60).map(one).collect::<Vec<_>>().join("; ")
        );
        let text = short_error(&nested);
        assert!(text.chars().count() <= ERROR_TEXT_MAX_CHARS + WIPE_ERROR_PREFIX.len() + 3);
        assert_eq!(text.matches(WIPE_ERROR_PREFIX).count(), 1);
        assert!(text.contains("0.png"));
        assert_eq!(short_error("Please choose an install folder"), "Please choose an install folder");
    }

    #[test]
    fn clean_install_carries_over_custom_media_folders_while_resetting_other_settings() {
        let root = fresh_temp_dir("carry_over_folders");
        let target = root.join("install");
        let appdata = root.join("appdata_rewind");
        let custom_clips = root.join("MyClips");
        let custom_snips = root.join("MySnips");
        fs::create_dir_all(&target).unwrap();
        fs::create_dir_all(&appdata).unwrap();
        fs::create_dir_all(&custom_clips).unwrap();
        fs::create_dir_all(&custom_snips).unwrap();

        let old_cfg = rewind::config::AppConfig {
            clips_folder: custom_clips.to_string_lossy().into_owned(),
            snip_folder: custom_snips.to_string_lossy().into_owned(),
            bitrate_mbps: 99,
            onboarding_completed: true,
            ..Default::default()
        };
        old_cfg.save_to_dir(&appdata).unwrap();

        let preserved = read_preserved_media_folders(&appdata);
        assert_eq!(
            preserved.clips_folder.as_deref(),
            Some(custom_clips.to_string_lossy().as_ref())
        );
        assert_eq!(
            preserved.snip_folder.as_deref(),
            Some(custom_snips.to_string_lossy().as_ref())
        );

        wipe_existing_rewind_data_at(&target, &[], std::slice::from_ref(&appdata), None).unwrap();
        assert!(!appdata.exists());
        write_preserved_media_folders(&appdata, &preserved).unwrap();

        let fresh = rewind::config::AppConfig::load_from_dir(&appdata);
        assert_eq!(fresh.clips_folder, custom_clips.to_string_lossy());
        assert_eq!(fresh.snip_folder, custom_snips.to_string_lossy());
        assert_eq!(fresh.bitrate_mbps, rewind::config::AppConfig::default().bitrate_mbps);
        assert!(!fresh.onboarding_completed);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_clean_install_that_stops_halfway_still_knows_the_custom_folders() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = fresh_temp_dir("carry_over_locked");
        let target = root.join("install");
        let appdata = root.join("appdata_rewind");
        let custom_clips = root.join("MyClips");
        for dir in [&target, &appdata, &custom_clips] {
            fs::create_dir_all(dir).unwrap();
        }
        rewind::config::AppConfig {
            clips_folder: custom_clips.to_string_lossy().into_owned(),
            ..Default::default()
        }
        .save_to_dir(&appdata)
        .unwrap();
        fs::write(appdata.join("zz_in_use.log"), b"x").unwrap();
        let locked = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(appdata.join("zz_in_use.log"))
            .unwrap();
        let wipe = || {
            let dirs = std::slice::from_ref(&appdata);
            wipe_keeping_media_folders(&target, &[], dirs, None, Some(&appdata))
        };
        assert!(wipe().is_err());
        drop(locked);
        wipe().unwrap();
        let fresh = rewind::config::AppConfig::load_from_dir(&appdata);
        assert_eq!(fresh.clips_folder, custom_clips.to_string_lossy());
        assert!(!appdata.join("zz_in_use.log").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_old_json_config_does_not_override_the_current_one() {
        let root = fresh_temp_dir("carry_over_stale_json");
        rewind::config::AppConfig::default().save_to_dir(&root).unwrap();
        let stale = serde_json::json!({ "clips_folder": root.join("Old").to_string_lossy() });
        fs::write(root.join("config.json"), stale.to_string()).unwrap();
        assert_eq!(read_preserved_media_folders(&root), PreservedMediaFolders::default());
        fs::remove_file(root.join("config.toml")).unwrap();
        assert!(read_preserved_media_folders(&root).clips_folder.is_some());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn clean_install_does_not_precreate_config_when_using_default_media_folders() {
        let root = fresh_temp_dir("default_folders");
        let appdata = root.join("appdata_rewind");
        fs::create_dir_all(&appdata).unwrap();
        rewind::config::AppConfig::default().save_to_dir(&appdata).unwrap();

        let preserved = read_preserved_media_folders(&appdata);
        assert_eq!(preserved, PreservedMediaFolders::default());

        let fresh_dir = root.join("fresh_appdata");
        write_preserved_media_folders(&fresh_dir, &preserved).unwrap();
        assert!(!fresh_dir.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn programs_of_this_session_are_recognised() {
        assert!(process_session(std::process::id()).is_some());
        assert_eq!(process_session(4), Some(0));
        assert_eq!(process_session(u32::MAX), None);
    }
}
