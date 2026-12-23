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

struct InstallerApp {
    install_dir: String,
    portable: bool,
    fresh_install: bool,
    phase: SetupPhase,
    corners_applied: bool,
    opened_at: Option<f64>,
    logo_blue_tex: egui::TextureHandle,
    logo_red_tex: egui::TextureHandle,
    glow_tex: egui::TextureHandle,
}

fn detect_existing_install() -> Option<(String, bool)> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(me) = std::env::current_exe() {
        if let Some(dir) = me.parent() {
            candidates.push(dir.to_path_buf());
        }
    }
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
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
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
            phase: SetupPhase::Ready,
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
        std::thread::spawn(move || {
            let res = perform_install(&dir, portable, fresh_install, &p_bg, true);
            if let Ok(mut guard) = r_bg.lock() {
                *guard = Some(res);
            }
        });
        self.phase = SetupPhase::Installing { progress, result };
    }
}

fn write_with_retry(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut last_err = None;
    for attempt in 0..5 {
        match fs::write(path, data) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                if attempt < 4 {
                    std::thread::sleep(std::time::Duration::from_millis(150));
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("write failed")))
}

fn graceful_stop_rewind() {
    let shutdown_res = rewind::ipc::send_request(&rewind::ipc::IpcRequest::ShutdownDaemon);
    if matches!(&shutdown_res, Ok(r) if !r.ok) {
        std::thread::sleep(std::time::Duration::from_millis(500));
    } else {
        for _ in 0..120 {
            if rewind::ipc::send_request(&rewind::ipc::IpcRequest::GetSnapshot).is_err() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    unsafe {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            FindWindowW, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
        };
        let title = rewind::win_ffi::to_wide_null("Rewind");
        if let Ok(hwnd) = FindWindowW(None, PCWSTR(title.as_ptr())) {
            if !hwnd.0.is_null() {
                let mut pid = 0_u32;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                if pid != 0
                    && pid != std::process::id()
                    && rewind::win_ffi::is_hwnd_process_exe(hwnd, "rewind.exe")
                {
                    let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(450));
}

fn force_stop_rewind_fallback() {
    let taskkill = rewind::win_ffi::system_exe("taskkill.exe");
    let ok = Command::new(&taskkill)
        .args(["/F", "/IM", "rewind.exe", "/IM", "rewind-daemon.exe", "/IM", "rewind-snip.exe"])
        .creation_flags(0x0800_0000)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !ok {
        let mut msg_w = rewind::win_ffi::to_wide_null("runas");
        let exe_w = rewind::win_ffi::to_wide_null(&taskkill.to_string_lossy());
        let args_w = rewind::win_ffi::to_wide_null(
            "/F /IM rewind.exe /IM rewind-daemon.exe /IM rewind-snip.exe",
        );
        unsafe {
            let _ = windows::Win32::UI::Shell::ShellExecuteW(
                None,
                windows::core::PCWSTR(msg_w.as_mut_ptr()),
                windows::core::PCWSTR(exe_w.as_ptr()),
                windows::core::PCWSTR(args_w.as_ptr()),
                windows::core::PCWSTR::null(),
                windows::Win32::UI::WindowsAndMessaging::SW_HIDE,
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(600));
    }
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
) -> Result<String, String> {
    if PAYLOAD_REWIND_UI.len() < 1024 || PAYLOAD_REWIND_DAEMON.len() < 1024 {
        return Err("Installer payloads are missing or incomplete".to_owned());
    }
    let ui_bytes = decompress_lzms(PAYLOAD_REWIND_UI, "rewind.exe")?;
    let daemon_bytes = decompress_lzms(PAYLOAD_REWIND_DAEMON, "rewind-daemon.exe")?;
    let snip_bytes = decompress_lzms(PAYLOAD_REWIND_SNIP, "rewind-snip.exe").ok();
    let trimmed = install_dir.trim().trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        return Err("Please choose an install folder".to_owned());
    }
    let target = PathBuf::from(trimmed);
    fs::create_dir_all(&target).map_err(|e| format!("Failed to create folder: {e}"))?;
    progress.store(22, Ordering::Release);

    graceful_stop_rewind();
    if fresh_install {
        force_stop_rewind_fallback();
        wipe_existing_rewind_data(&target);
    }
    progress.store(42, Ordering::Release);

    let ui_exe = target.join("rewind.exe");
    let daemon_exe = target.join("rewind-daemon.exe");

    if write_with_retry(&ui_exe, &ui_bytes).is_err() {
        force_stop_rewind_fallback();
        write_with_retry(&ui_exe, &ui_bytes)
            .map_err(|e| format!("Failed to write rewind.exe: {e}"))?;
    }
    progress.store(64, Ordering::Release);

    if write_with_retry(&daemon_exe, &daemon_bytes).is_err() {
        force_stop_rewind_fallback();
        write_with_retry(&daemon_exe, &daemon_bytes)
            .map_err(|e| format!("Failed to write rewind-daemon.exe: {e}"))?;
    }
    if let Some(snip_data) = snip_bytes {
        let snip_exe = target.join("rewind-snip.exe");
        if write_with_retry(&snip_exe, &snip_data).is_err() {
            force_stop_rewind_fallback();
            write_with_retry(&snip_exe, &snip_data)
                .map_err(|e| format!("Failed to write rewind-snip.exe: {e}"))?;
        }
    }
    progress.store(78, Ordering::Release);

    let ico_path = target.join("rewind.ico");
    let _ = fs::write(&ico_path, rewind::app_icon::default_ico_bytes());

    let flag_path = target.join("portable.flag");
    let dir_str = target.to_string_lossy().into_owned();
    if portable {
        fs::write(&flag_path, b"portable\n")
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
            let same = fs::canonicalize(&me).ok() == fs::canonicalize(&uninstaller).ok();
            if !same {
                let _ = fs::copy(me, &uninstaller);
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
            match res {
                Ok(_) => self.phase = SetupPhase::Done { done_at: now },
                Err(e) => self.phase = SetupPhase::Error(e),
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
                                    egui::RichText::new("If Windows asks for permission (UAC), click Yes so your clip hotkey works inside games.")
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
        "All Rewind files, settings, and saved clips will be wiped.",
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
    // The logon task is created with highest privileges, so removing it from an
    // unelevated uninstaller may be denied; leaving it behind only costs a failed
    // task run at the next logon, never a reinstall of Rewind.
    let _ = Command::new(rewind::win_ffi::system_exe("schtasks.exe"))
        .args([
            "/delete",
            "/tn",
            rewind::win_ffi::STARTUP_TASK_NAME,
            "/f",
        ])
        .creation_flags(0x0800_0000)
        .output();
    let _ = Command::new(rewind::win_ffi::system_exe("reg.exe"))
        .args(["delete", UNINSTALL_KEY, "/f"])
        .creation_flags(0x0800_0000)
        .output();
}

fn wipe_existing_rewind_data(target: &Path) {
    let mut clip_dirs = vec![rewind::config::default_clips_folder()];
    let mut data_dirs = vec![target.join("data")];
    if let Ok(appdata) = std::env::var("APPDATA") {
        data_dirs.push(PathBuf::from(appdata).join("Rewind"));
    }

    for dir in &data_dirs {
        if dir.join("config.toml").exists() || dir.join("config.json").exists() {
            let cfg = rewind::config::AppConfig::load_from_dir(dir);
            let p = PathBuf::from(cfg.clips_folder);
            if !clip_dirs.iter().any(|existing| existing == &p) {
                clip_dirs.push(p);
            }
        }
    }

    for dir in &data_dirs {
        if dir.exists() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    for clips_dir in clip_dirs {
        if !clips_dir.exists() {
            continue;
        }
        let is_dedicated_clips_dir = clips_dir.parent().is_some()
            && clips_dir
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.eq_ignore_ascii_case("Rewind") || n.eq_ignore_ascii_case("RewindClips"))
                .unwrap_or(false);
        if is_dedicated_clips_dir {
            let _ = fs::remove_dir_all(&clips_dir);
        } else {
            let _ = fs::remove_dir_all(clips_dir.join(".thumbnails"));
            remove_clips_recursive(&clips_dir);
        }
    }

    remove_shortcuts_and_registry();
}

fn is_reparse_point(p: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    match fs::symlink_metadata(p) {
        Ok(m) => m.file_type().is_symlink() || (m.file_attributes() & 0x0400) != 0,
        Err(_) => false,
    }
}

fn remove_clips_recursive(dir: &Path) {
    if is_reparse_point(dir) {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if is_reparse_point(&p) {
            continue;
        }
        if p.is_dir() {
            remove_clips_recursive(&p);
            let _ = fs::remove_dir(&p);
        } else if p.is_file() {
            let is_clip = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| {
                    e.eq_ignore_ascii_case("mp4")
                        || e.eq_ignore_ascii_case("mkv")
                        || e.eq_ignore_ascii_case("spool")
                })
                .unwrap_or(false);
            if is_clip {
                let _ = fs::remove_file(p);
            }
        }
    }
}

fn run_uninstall() {
    graceful_stop_rewind();
    force_stop_rewind_fallback();
    let target_dir = detect_existing_install()
        .map(|(d, _)| PathBuf::from(d))
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Path::to_path_buf))
                .filter(|d| d.join("rewind.exe").exists())
        });
    remove_shortcuts_and_registry();
    let _ = rewind::win_ffi::set_win_shift_s_disabled(false);
    if let Some(dir) = target_dir {
        let escaped_dir = dir.to_string_lossy().replace('\'', "''");
        let ps = format!(
            "$d='{escaped_dir}';Start-Sleep -Seconds 2;foreach($f in @('rewind.exe','rewind-daemon.exe','rewind-snip.exe','rewind.ico','portable.flag','Rewind-Uninstall.exe')){{Remove-Item -LiteralPath (Join-Path $d $f) -Force -ErrorAction SilentlyContinue}};Remove-Item -LiteralPath (Join-Path $d 'data') -Recurse -Force -ErrorAction SilentlyContinue;if((Test-Path -LiteralPath $d) -and ((Get-ChildItem -LiteralPath $d -Force -ErrorAction SilentlyContinue | Measure-Object).Count -eq 0)){{Remove-Item -LiteralPath $d -Force -ErrorAction SilentlyContinue}}"
        );
        let _ = Command::new(rewind::win_ffi::system_exe("WindowsPowerShell\\v1.0\\powershell.exe"))
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
            .current_dir(std::env::temp_dir())
            .creation_flags(0x0800_0000)
            .spawn();
    }
}

fn main() -> eframe::Result<()> {
    rewind::win_ffi::harden_dll_search_order();
    if std::env::args().any(|a| a == "--uninstall") {
        run_uninstall();
        return Ok(());
    }
    if std::env::args().any(|a| matches!(a.as_str(), "--silent" | "--quiet" | "/S" | "/s")) {
        let (dir, portable) = default_install_target();
        let progress = AtomicU32::new(0);
        if perform_install(&dir, portable, false, &progress, false).is_err() {
            std::process::exit(1);
        }
        return Ok(());
    }
    let icon_rgba =
        rewind::app_icon::render_icon_rgba(rewind::config::AccentColor::Blue.color(), 256);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Rewind Setup")
            .with_inner_size([520.0, 500.0])
            .with_resizable(false)
            .with_decorations(false)
            .with_icon(std::sync::Arc::new(egui::IconData {
                rgba: icon_rgba,
                width: 256,
                height: 256,
            })),
        ..Default::default()
    };
    eframe::run_native(
        "Rewind",
        options,
        Box::new(|cc| Ok(Box::new(InstallerApp::new(cc)))),
    )
}
