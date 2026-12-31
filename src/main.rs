#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod art;
mod gl_interop;
mod scene;
mod state;
mod ui;
mod wgpu_nv12;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use egui::{Color32, Rounding, Stroke, Visuals};
use state::RewindUiState;

struct RewindApp {
    state: RewindUiState,
    wgpu_render_state: Option<eframe::egui_wgpu::RenderState>,
    dropped_textures: Vec<egui::TextureId>,
    dx12_guard_dir: Option<PathBuf>,
    dx12_frames: u8,
    corners_applied: bool,
    last_inner_rect: Option<egui::Rect>,
    last_client_size: Option<(i32, i32)>,
    last_outer_pos: Option<(i32, i32)>,
    last_viewport_rects: Option<(Option<egui::Rect>, Option<egui::Rect>)>,
    startup_focus_done: bool,
}

fn take_dropped_textures(
    ctx: &egui::Context,
) -> (
    Vec<(egui::TextureId, egui::epaint::ImageDelta)>,
    Vec<egui::TextureId>,
) {
    let textures = ctx.tex_manager();
    let mut textures = textures.write();
    let delta = textures.take_delta();
    let (dropped, alive): (Vec<_>, Vec<_>) = delta
        .set
        .into_iter()
        .partition(|(id, _)| delta.free.contains(id));
    for (id, image) in alive {
        textures.set(id, image);
    }
    (dropped, delta.free)
}

impl RewindApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        win_w: f32,
        dx12_guard_dir: Option<PathBuf>,
    ) -> Self {
        setup_fonts(&cc.egui_ctx);
        apply_dark_fluent_visuals(&cc.egui_ctx);
        let mut state = RewindUiState::connect_and_init();
        let wgpu_render_state = cc.wgpu_render_state.clone();
        if let Some(rs) = &wgpu_render_state {
            wgpu_nv12::init(rs);
            state.ui_renderer = "Dx12";
            state.player_zc_supported.store(false, Ordering::Release);
        } else {
            wgpu_nv12::reset_inactive();
            state.ui_renderer = "OpenGL";
            let zc_ok = cc.gl.as_deref().is_some_and(gl_interop::probe_support);
            state.player_zc_supported.store(zc_ok, Ordering::Release);
        }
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
            wgpu_render_state,
            dropped_textures: Vec::new(),
            dx12_guard_dir,
            dx12_frames: 0,
            corners_applied: false,
            last_inner_rect: None,
            last_client_size: None,
            last_outer_pos: None,
            last_viewport_rects: None,
            startup_focus_done: false,
        }
    }
}

impl eframe::App for RewindApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        ui::rtl::mirror_input(ctx, raw_input);
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(rs) = &self.wgpu_render_state {
            if !self.dropped_textures.is_empty() {
                rs.queue.submit([]);
                let mut renderer = rs.renderer.write();
                for id in self.dropped_textures.drain(..) {
                    renderer.free_texture(&id);
                }
            }
            if self.state.selected_clip_id.is_none() {
                wgpu_nv12::release_textures(rs);
            }
        }
        if !self.corners_applied {
            self.corners_applied = rewind::win_ffi::apply_win11_rounded_corners_to_active_window();
        }
        if !self.startup_focus_done && self.corners_applied {
            self.startup_focus_done = true;
            if !ctx.input(|i| i.focused) {
                rewind::win_ffi::activate_own_window_async();
            }
        }
        let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if !self.state.viewport_fullscreen_applied && !is_maximized {
            let (inner_rect, outer_rect) =
                ctx.input(|i| (i.viewport().inner_rect, i.viewport().outer_rect));
            if let Some(r) = inner_rect {
                if r.width() >= 900.0 && r.height() >= 560.0 {
                    self.last_inner_rect = Some(r);
                }
            }
            let current_rects = Some((inner_rect, outer_rect));
            if self.last_viewport_rects != current_rects {
                self.last_viewport_rects = current_rects;
                if let Some((w, h)) = rewind::win_ffi::own_client_size() {
                    if w >= 900 && h >= 560 {
                        self.last_client_size = Some((w, h));
                    }
                }
                if let Some((x, y, _, _)) = rewind::win_ffi::own_window_rect() {
                    self.last_outer_pos = Some((x, y));
                }
            }
        }
        let clip_open_before = self.state.selected_clip_id.is_some();
        ui::render_app(ctx, &mut self.state);
        if rewind::win_ffi::hotkey_event(false,false) {
            ui::close_from_hotkey(ctx,&mut self.state,ctx.input(|i|i.time));
        }
        if let Some(rs) = &self.wgpu_render_state {
            let (unsent, dropped) = take_dropped_textures(ctx);
            let mut renderer = rs.renderer.write();
            for (id, image) in &unsent {
                renderer.update_texture(&rs.device, &rs.queue, *id, image);
            }
            self.dropped_textures = dropped;
            if !self.dropped_textures.is_empty()
                || (clip_open_before && self.state.selected_clip_id.is_none())
            {
                ctx.request_repaint();
            }
        }
        if self.dx12_guard_dir.is_some() {
            self.dx12_frames = self.dx12_frames.saturating_add(1);
            if self.dx12_frames >= 3 {
                if let Some(dir) = self.dx12_guard_dir.take() {
                    wgpu_nv12::clear_dx12_guard(&dir);
                }
            } else {
                ctx.request_repaint();
            }
        }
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
        let import_pending = rewind::config::import_pending(&dir);
        let mut cfg = if let Some(pending) = self.state.pending_config_update.take() {
            if !import_pending && self.state.restarting_from_pid.is_none() {
                let _ = rewind::ipc::send_request_with_timeout(&rewind::ipc::IpcRequest::UpdateConfig(pending.clone()), 1000);
            }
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
        if !import_pending {
            let _ = cfg.save_to_dir(&dir);
        }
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
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .push("segoe_ui".to_owned());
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
    #[cfg(target_os = "windows")]
    let scale = rewind::win_ffi::primary_monitor_scale();
    #[cfg(not(target_os = "windows"))]
    let scale = 1.0_f32;
    let saved_size = if stale_fullscreen {
        None
    } else {
        cfg.window_width.zip(cfg.window_height)
    };
    let saved = rewind::win_ffi::restored_window_size(saved_size, (screen_w, screen_h), scale);
    let (win_w, win_h) = saved.unwrap_or_else(|| {
        rewind::win_ffi::default_window_size(
            (screen_w, screen_h),
            scale,
            cfg.app_size_pct,
            cfg.ui_theme == rewind::config::UiTheme::Medal,
        )
    });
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
    if saved.is_some() {
        if let Some(corner) = cfg.window_x.zip(cfg.window_y) {
            let size_px = ((win_w * scale) as i32, (win_h * scale) as i32);
            let corner = rewind::win_ffi::work_area_near(corner, size_px).and_then(|area| {
                rewind::win_ffi::restored_window_corner(corner, (win_w, win_h), area, scale)
            });
            if let Some(corner) = corner {
                viewport = viewport.with_position(corner);
            }
        }
    }

    #[cfg(target_os = "windows")]
    rewind::win_ffi::raise_ui_thread_priority();

    let force_glow = std::env::var("REWIND_RENDERER")
        .is_ok_and(|v| v.eq_ignore_ascii_case("glow") || v.eq_ignore_ascii_case("opengl"));
    if !force_glow {
        let env_backends = eframe::wgpu::util::backend_bits_from_env();
        let crashed_before = env_backends.is_none()
            && wgpu_nv12::dx12_marked_crashed(&app_dir, env!("CARGO_PKG_VERSION"));
        if crashed_before {
            rewind::log::warn(
                "wgpu_nv12",
                "Previous DX12 startup crashed, falling back to OpenGL",
            );
        } else {
            for backends in wgpu_nv12::candidate_wgpu_backends(env_backends) {
                if env_backends.is_none() {
                    wgpu_nv12::mark_dx12_starting(&app_dir, env!("CARGO_PKG_VERSION"));
                }
                let probed_power = if env_backends.is_none() {
                    let Some(pref) = wgpu_nv12::probe_wgpu_backend(backends) else {
                        wgpu_nv12::clear_dx12_guard(&app_dir);
                        continue;
                    };
                    pref
                } else {
                    eframe::wgpu::PowerPreference::HighPerformance
                };
                let started = Arc::new(AtomicBool::new(false));
                let started_cb = Arc::clone(&started);
                let guard_dir = env_backends.is_none().then(|| app_dir.clone());
                let mut wgpu_options = eframe::egui_wgpu::WgpuConfiguration {
                    supported_backends: backends,
                    present_mode: eframe::wgpu::PresentMode::AutoVsync,
                    desired_maximum_frame_latency: Some(2),
                    power_preference: eframe::wgpu::util::power_preference_from_env()
                        .unwrap_or(probed_power),
                    on_surface_error: Arc::new(|err| match err {
                        eframe::wgpu::SurfaceError::Outdated | eframe::wgpu::SurfaceError::Lost => {
                            eframe::egui_wgpu::SurfaceErrorAction::RecreateSurface
                        }
                        other => {
                            rewind::log::warn(
                                "wgpu",
                                &format!("Dropped frame with surface error: {other}"),
                            );
                            eframe::egui_wgpu::SurfaceErrorAction::SkipFrame
                        }
                    }),
                    ..Default::default()
                };
                wgpu_options.device_descriptor = Arc::new(|adapter| {
                    let base_limits = if adapter.get_info().backend == eframe::wgpu::Backend::Gl {
                        eframe::wgpu::Limits::downlevel_webgl2_defaults()
                    } else {
                        eframe::wgpu::Limits::default()
                    };
                    let max_tex = adapter.limits().max_texture_dimension_2d.min(8192);
                    eframe::wgpu::DeviceDescriptor {
                        label: Some("rewind_wgpu_device"),
                        required_features: eframe::wgpu::Features::default(),
                        required_limits: eframe::wgpu::Limits {
                            max_texture_dimension_2d: max_tex,
                            ..base_limits
                        },
                        memory_hints: eframe::wgpu::MemoryHints::MemoryUsage,
                    }
                });
                let options = eframe::NativeOptions {
                    renderer: eframe::Renderer::Wgpu,
                    viewport: viewport.clone(),
                    vsync: true,
                    wgpu_options,
                    ..Default::default()
                };
                let creator: eframe::AppCreator<'_> = Box::new(move |cc| {
                    if env_backends.is_none()
                        && cc.wgpu_render_state.as_ref().is_some_and(|rs| {
                            rs.adapter.get_info().device_type == eframe::wgpu::DeviceType::Cpu
                        })
                    {
                        return Err("software wgpu adapter rejected".into());
                    }
                    let app = RewindApp::new(cc, win_w, guard_dir);
                    started_cb.store(true, Ordering::Release);
                    Ok(Box::new(app))
                });
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    eframe::run_native("Rewind", options, creator)
                }));
                let reason = match res {
                    Ok(Ok(())) => {
                        if env_backends.is_none() {
                            wgpu_nv12::clear_dx12_guard(&app_dir);
                        }
                        return Ok(());
                    }
                    Ok(Err(err)) if started.load(Ordering::Acquire) => {
                        if env_backends.is_none() {
                            wgpu_nv12::clear_dx12_guard(&app_dir);
                        }
                        return Err(err);
                    }
                    Ok(Err(err)) => {
                        if env_backends.is_none() {
                            wgpu_nv12::clear_dx12_guard(&app_dir);
                        }
                        err.to_string()
                    }
                    Err(_) => "panic, see the error above".to_owned(),
                };
                wgpu_nv12::reset_inactive();
                rewind::log::warn(
                    "wgpu_nv12",
                    &format!("wgpu backend {backends:?} failed ({reason}), trying fallback"),
                );
            }
        }
    }

    wgpu_nv12::reset_inactive();
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport,
        vsync: true,
        ..Default::default()
    };

    eframe::run_native(
        "Rewind",
        options,
        Box::new(move |cc| Ok(Box::new(RewindApp::new(cc, win_w, None)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropped_textures_never_reach_the_painter_as_frees() {
        let ctx = egui::Context::default();
        let image = egui::ColorImage::new([4, 4], Color32::RED);
        let load = |name: &str| ctx.load_texture(name, image.clone(), Default::default());
        let mut old = None;
        let mut kept = None;
        let _ = ctx.run(egui::RawInput::default(), |_| old = Some(load("old")));
        let old_id = old.as_ref().unwrap().id();

        let mut fresh_id = egui::TextureId::Managed(0);
        let mut taken = (Vec::new(), Vec::new());
        let out = ctx.run(egui::RawInput::default(), |c| {
            let fresh = load("fresh");
            fresh_id = fresh.id();
            kept = Some(load("kept"));
            drop(fresh);
            old = None;
            taken = take_dropped_textures(c);
        });
        let (unsent, dropped) = &taken;
        assert_eq!(unsent.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [fresh_id]);
        assert_eq!(*dropped, [fresh_id, old_id]);
        assert!(out.textures_delta.free.is_empty());
        let sent: Vec<_> = out.textures_delta.set.iter().map(|(id, _)| *id).collect();
        assert!(sent.contains(&kept.as_ref().unwrap().id()) && !sent.contains(&fresh_id));

        let _ = ctx.run(egui::RawInput::default(), |c| taken = take_dropped_textures(c));
        assert!(taken.0.is_empty() && taken.1.is_empty());
    }
}
