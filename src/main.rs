#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod art;
mod gl_interop;
mod scene;
mod state;
mod ui;

use egui::{Color32, Rounding, Stroke, Visuals};
use state::RewindUiState;

struct RewindApp {
    state: RewindUiState,
    corners_applied: bool,
    last_inner_rect: Option<egui::Rect>,
    last_client_size: Option<(i32, i32)>,
    last_outer_pos: Option<(i32, i32)>,
}

impl RewindApp {
    fn new(cc: &eframe::CreationContext<'_>, win_w: f32) -> Self {
        setup_fonts(&cc.egui_ctx);
        apply_dark_fluent_visuals(&cc.egui_ctx);
        let mut state = RewindUiState::connect_and_init();
        let zc_ok = cc.gl.as_deref().is_some_and(gl_interop::probe_support);
        state
            .player_zc_supported
            .store(zc_ok, std::sync::atomic::Ordering::Release);
        state.preload_background_sync(&cc.egui_ctx, win_w);
        for arg in std::env::args().skip(1) {
            if arg == "--onboarding" {
                state.force_onboarding_preview = true;
                state.onboarding_step = 0;
            } else if let Some(v) = arg.strip_prefix("--onboarding=") {
                state.force_onboarding_preview = true;
                state.onboarding_step = v.parse::<usize>().unwrap_or(0).min(3);
            }
        }
        Self {
            state,
            corners_applied: false,
            last_inner_rect: None,
            last_client_size: None,
            last_outer_pos: None,
        }
    }
}

impl eframe::App for RewindApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.corners_applied {
            self.corners_applied = rewind::win_ffi::apply_win11_rounded_corners_to_active_window();
        }
        let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if !self.state.viewport_fullscreen_applied && !is_maximized {
            if let Some(r) = ctx.input(|i| i.viewport().inner_rect) {
                if r.width() >= 900.0 && r.height() >= 560.0 {
                    self.last_inner_rect = Some(r);
                }
            }
            if let Some((w, h)) = rewind::win_ffi::own_client_size() {
                if w >= 900 && h >= 560 {
                    self.last_client_size = Some((w, h));
                }
            }
            if let Some((x, y, _, _)) = rewind::win_ffi::own_window_rect() {
                self.last_outer_pos = Some((x, y));
            }
        }
        ui::render_app(ctx, &mut self.state);
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if self.state.selected_clip_id.is_some() {
            let _ = rewind::ipc::send_request_with_timeout(
                &rewind::ipc::IpcRequest::SetPlaybackPause(false),
                500,
            );
        }
        if let Some(gl_ctx) = gl {
            gl_interop::cleanup(gl_ctx);
        }
        let dir = rewind::config::AppConfig::app_data_dir();
        let mut cfg = if let Some(pending) = self.state.pending_config_update.take() {
            pending
        } else if self.state.snapshot_loaded {
            self.state.snapshot.config.clone()
        } else {
            rewind::config::AppConfig::load_from_dir(&dir)
        };
        if !self.state.viewport_fullscreen_applied {
            if let Some((w, h)) = rewind::win_ffi::own_client_size()
                .filter(|&(w, h)| w >= 900 && h >= 560)
                .or(self.last_client_size)
            {
                cfg.window_width = Some(w.clamp(960, 3840));
                cfg.window_height = Some(h.clamp(600, 2160));
                if let Some((x, y)) = rewind::win_ffi::own_window_rect()
                    .map(|(x, y, _, _)| (x, y))
                    .or(self.last_outer_pos)
                {
                    cfg.window_x = Some(x);
                    cfg.window_y = Some(y);
                }
            }
        }
        cfg.last_tab = Some(self.state.active_tab.as_str().to_owned());
        let _ = cfg.save_to_dir(&dir);
    }
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();

    #[cfg(target_os = "windows")]
    {
        if let Ok(data) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
            fonts
                .font_data
                .insert("segoe_ui".to_owned(), egui::FontData::from_owned(data));
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "segoe_ui".to_owned());
        }
        if let Ok(sym) = std::fs::read(r"C:\Windows\Fonts\seguisym.ttf") {
            fonts
                .font_data
                .insert("segoe_sym".to_owned(), egui::FontData::from_owned(sym));
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .push("segoe_sym".to_owned());
        }
    }

    let base_chain = fonts
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    for (family, file) in [
        ("segoe_semibold", r"C:\Windows\Fonts\seguisb.ttf"),
        ("segoe_bold", r"C:\Windows\Fonts\segoeuib.ttf"),
    ] {
        let mut chain = base_chain.clone();
        #[cfg(target_os = "windows")]
        if let Ok(data) = std::fs::read(file) {
            fonts
                .font_data
                .insert(family.to_owned(), egui::FontData::from_owned(data));
            chain.insert(0, family.to_owned());
        }
        fonts
            .families
            .insert(egui::FontFamily::Name(family.into()), chain);
    }

    ctx.set_fonts(fonts);
}

fn apply_dark_fluent_visuals(ctx: &egui::Context) {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = Color32::from_rgb(12, 12, 14);
    visuals.window_fill = Color32::from_rgb(24, 24, 28);
    visuals.extreme_bg_color = Color32::from_rgb(18, 18, 21);
    visuals.window_rounding = Rounding::same(10.0);
    visuals.window_stroke = Stroke::new(1.0_f32, Color32::from_rgb(44, 44, 50));
    visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(24, 24, 28);
    visuals.widgets.noninteractive.bg_stroke =
        Stroke::new(1.0_f32, Color32::from_rgb(44, 44, 50));
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(30, 30, 34);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(50, 50, 56));
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(40, 40, 46);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(72, 72, 80));
    ctx.set_visuals(visuals);
}

fn main() -> eframe::Result<()> {
    let Some(_ui_guard) = rewind::win_ffi::acquire_ui_single_instance_or_focus() else {
        return Ok(());
    };
    std::panic::set_hook(Box::new(|info| {
        use std::io::Write;
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".to_owned());
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_owned()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_owned()
        };
        rewind::log::error("rewind-ui", &format!("PANIC at {loc}: {msg}"));
        let dir = rewind::config::AppConfig::app_data_dir();
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("ui_panic.log"))
        {
            let _ = writeln!(f, "{info}");
        }
    }));
    let app_dir = rewind::config::AppConfig::app_data_dir();
    let cfg = rewind::config::AppConfig::load_from_dir(&app_dir);
    let init_accent = cfg.effective_accent_color();
    let icon_rgba = rewind::app_icon::render_icon_rgba(init_accent, 256);

    let fs_marker = app_dir.join(".fullscreen_active");
    let stale_fullscreen = fs_marker.exists();
    if stale_fullscreen {
        let _ = std::fs::remove_file(&fs_marker);
    }
    #[cfg(target_os = "windows")]
    let (screen_w, screen_h) = unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN,
        };
        (
            GetSystemMetrics(SM_CXSCREEN).max(1280) as f32,
            GetSystemMetrics(SM_CYSCREEN).max(720) as f32,
        )
    };
    #[cfg(not(target_os = "windows"))]
    let (screen_w, screen_h) = (1920.0_f32, 1080.0_f32);
    let raw_w = (cfg.window_width.unwrap_or(1280) as f32).clamp(960.0, 3840.0);
    let raw_h = (cfg.window_height.unwrap_or(800) as f32).clamp(600.0, 2160.0);
    let oversized_saved = raw_w >= screen_w - 40.0 && raw_h >= screen_h - 60.0;
    let saved_size_bogus = cfg.window_width.is_some_and(|w| w <= 961)
        && cfg.window_height.is_some_and(|h| h <= 601);
    let reset_size = stale_fullscreen || oversized_saved || saved_size_bogus;
    let win_w = if reset_size { 1280.0 } else { raw_w };
    let win_h = if reset_size { 800.0 } else { raw_h };
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Rewind")
        .with_inner_size([win_w, win_h])
        .with_min_inner_size([960.0, 600.0])
        .with_decorations(false)
        .with_resizable(true)
        .with_transparent(false)
        .with_icon(std::sync::Arc::new(egui::IconData {
            rgba: icon_rgba,
            width: 256,
            height: 256,
        }));
    if !reset_size {
        if let (Some(wx), Some(wy)) = (cfg.window_x, cfg.window_y) {
            let wx = wx as f32;
            let wy = wy as f32;
            #[cfg(target_os = "windows")]
            let (vx, vy, vr, vb) = unsafe {
                use windows::Win32::Foundation::RECT;
                use windows::Win32::UI::WindowsAndMessaging::{
                    GetSystemMetrics, SystemParametersInfoW, SM_CXVIRTUALSCREEN,
                    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SPI_GETWORKAREA,
                    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
                };
                let mut work = RECT::default();
                if SystemParametersInfoW(
                    SPI_GETWORKAREA,
                    0,
                    Some((&mut work as *mut RECT).cast()),
                    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
                )
                .is_ok()
                    && work.right > work.left
                    && work.bottom > work.top
                {
                    (
                        work.left as f32,
                        work.top as f32,
                        work.right as f32,
                        work.bottom as f32,
                    )
                } else {
                    let vx = GetSystemMetrics(SM_XVIRTUALSCREEN) as f32;
                    let vy = GetSystemMetrics(SM_YVIRTUALSCREEN) as f32;
                    let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1280) as f32;
                    let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(720) as f32;
                    (vx, vy, vx + vw, vy + vh)
                }
            };
            #[cfg(not(target_os = "windows"))]
            let (vx, vy, vr, vb) = (0.0_f32, 0.0_f32, 3840.0_f32, 2160.0_f32);
            if wy >= vy && wy + 46.0 <= vb && wx + win_w - 40.0 >= vx {
                let max_x = (vr - win_w).max(vx);
                let max_y = (vb - win_h).max(vy);
                viewport = viewport.with_position([wx.clamp(vx, max_x), wy.clamp(vy, max_y)]);
            }
        }
    }

    let options = eframe::NativeOptions {
        viewport,
        vsync: true,
        ..Default::default()
    };

    eframe::run_native(
        "Rewind",
        options,
        Box::new(move |cc| Ok(Box::new(RewindApp::new(cc, win_w)))),
    )
}
