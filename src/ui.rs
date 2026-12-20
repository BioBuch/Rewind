use crate::art::{
    paint_empty_thumb_surface, paint_fluent_background_reveal, paint_game_badge_initial,
    paint_icon, paint_icon_stroke, paint_rounded_image, UiIcon,
};
use crate::state::{
    ActivePopup, FilterPill, NavTab, RebindTarget, RewindUiState, SettingsCategory, SortOrder,
    UpdateStatus, ViewMode,
};
use egui::{
    Align, Color32, CursorIcon, FontId, Id, Key, Layout, Margin, Order, Pos2, Rect, Response,
    RichText, Rounding, Sense, Shadow, Shape, Stroke, TextEdit, TextureOptions, Ui, Vec2,
    ViewportCommand,
};
use rewind::config::{
    AccentColor, AppConfig, ClipLength, ContainerFormat, EncoderPreference, FrameRate, RateControl,
    Resolution, UiTheme, VideoCodec,
};
use rewind::game_detector::normalize_game_entry;
use rewind::game_icons::STEAMGRIDDB_API_KEY_URL;
use rewind::ipc::IpcRequest;
use rewind::library::ClipRecord;
use rewind::updater::{open_url, CURRENT_VERSION, RELEASES_PAGE_URL};
use rewind::win_ffi::{
    copy_file_to_clipboard, pick_exe_file_dialog, pick_image_file_dialog,
    set_active_window_borderless_fullscreen,
};
use std::f32::consts::{FRAC_PI_2, TAU};

#[derive(Debug, Clone, Copy)]
struct ThemeAccent(Color32);

impl ThemeAccent {
    fn from_config(cfg: &AppConfig) -> Self {
        Self(cfg.effective_accent_color())
    }

    fn color(self) -> Color32 {
        self.0
    }

    fn soft_bg(self) -> Color32 {
        Color32::from_rgba_unmultiplied(self.0.r(), self.0.g(), self.0.b(), 38)
    }
}

thread_local! {
    static THEME_SWEEP: std::cell::Cell<Option<(Pos2, f32, Color32, Color32)>> =
        const { std::cell::Cell::new(None) };
}

fn sweep_color(pos: Pos2, c: Color32) -> Color32 {
    THEME_SWEEP.with(|cell| {
        let Some((origin, radius, old_ac, new_ac)) = cell.get() else {
            return c;
        };
        if c != new_ac {
            return c;
        }
        let dist = pos.distance(origin);
        let blend = ((radius - dist) * 0.5).clamp(0.0, 1.0);
        lerp_color(old_ac, new_ac, blend)
    })
}

fn sweep_soft_bg(pos: Pos2, ac: Color32) -> Color32 {
    let c = sweep_color(pos, ac);
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 36)
}

#[derive(Debug, Clone, Copy)]
struct UiPalette {
    bar_bg: Color32,
    sidebar_bg: Color32,
    card_bg: Color32,
    card_hover: Color32,
    pill_bg: Color32,
    popover_bg: Color32,
    border: Color32,
    border_bright: Color32,
    icon_box_bg: Color32,
    divider_col: Color32,
    track_bg: Color32,
    nav_hover_bg: Color32,
    card_frameless: bool,
}

impl UiPalette {
    const fn default_dark() -> Self {
        Self {
            bar_bg: Color32::from_rgb(13, 13, 16),
            sidebar_bg: Color32::from_rgb(11, 11, 14),
            card_bg: Color32::from_rgb(19, 19, 23),
            card_hover: Color32::from_rgb(26, 26, 32),
            pill_bg: Color32::from_rgb(22, 22, 27),
            popover_bg: Color32::from_rgb(19, 19, 23),
            border: Color32::from_rgba_premultiplied(20, 20, 20, 20),
            border_bright: Color32::from_rgba_premultiplied(46, 46, 46, 46),
            icon_box_bg: Color32::from_rgb(29, 29, 36),
            divider_col: Color32::from_rgba_premultiplied(16, 16, 16, 16),
            track_bg: Color32::from_rgb(39, 39, 46),
            nav_hover_bg: Color32::from_rgba_premultiplied(18, 18, 18, 18),
            card_frameless: false,
        }
    }

    const fn medal_dark() -> Self {
        Self {
            bar_bg: Color32::from_rgb(0x16, 0x16, 0x17),
            sidebar_bg: Color32::from_rgb(0x1F, 0x1F, 0x20),
            card_bg: Color32::from_rgb(0x16, 0x16, 0x17),
            card_hover: Color32::from_rgb(0x28, 0x28, 0x29),
            pill_bg: Color32::from_rgb(0x28, 0x28, 0x29),
            popover_bg: Color32::from_rgb(0x1F, 0x1F, 0x20),
            border: Color32::from_rgb(0x3B, 0x3B, 0x3C),
            border_bright: Color32::from_rgb(0x4E, 0x4E, 0x4F),
            icon_box_bg: Color32::from_rgb(0x28, 0x28, 0x29),
            divider_col: Color32::from_rgb(0x3B, 0x3B, 0x3C),
            track_bg: Color32::from_rgb(0x43, 0x43, 0x44),
            nav_hover_bg: Color32::from_rgb(0x28, 0x28, 0x29),
            card_frameless: true,
        }
    }

    fn from_ambient(ambient: Color32) -> Self {
        let ar = ambient.r();
        let ag = ambient.g();
        let ab = ambient.b();
        Self {
            bar_bg: Color32::from_rgba_unmultiplied(ar / 2 + 6, ag / 2 + 6, ab / 2 + 7, 175),
            sidebar_bg: Color32::from_rgba_unmultiplied(ar / 2 + 5, ag / 2 + 5, ab / 2 + 6, 175),
            card_bg: Color32::from_rgba_unmultiplied(
                ar.saturating_add(8),
                ag.saturating_add(8),
                ab.saturating_add(9),
                148,
            ),
            card_hover: Color32::from_rgba_unmultiplied(
                ar.saturating_add(18),
                ag.saturating_add(18),
                ab.saturating_add(20),
                178,
            ),
            pill_bg: Color32::from_rgba_unmultiplied(
                ar.saturating_add(14),
                ag.saturating_add(14),
                ab.saturating_add(16),
                165,
            ),
            popover_bg: Color32::from_rgba_unmultiplied(
                ar.saturating_add(12),
                ag.saturating_add(12),
                ab.saturating_add(14),
                238,
            ),
            border: Color32::from_rgba_unmultiplied(
                ar.saturating_add(16),
                ag.saturating_add(16),
                ab.saturating_add(18),
                42,
            ),
            border_bright: Color32::from_rgba_unmultiplied(
                ar.saturating_add(34),
                ag.saturating_add(34),
                ab.saturating_add(38),
                72,
            ),
            icon_box_bg: Color32::from_rgba_unmultiplied(255, 255, 255, 16),
            divider_col: Color32::from_rgba_unmultiplied(255, 255, 255, 18),
            track_bg: Color32::from_rgba_unmultiplied(255, 255, 255, 34),
            nav_hover_bg: Color32::from_rgba_unmultiplied(255, 255, 255, 22),
            card_frameless: false,
        }
    }
}

thread_local! {
    static UI_PAL: std::cell::Cell<UiPalette> = const { std::cell::Cell::new(UiPalette::default_dark()) };
    static UI_PAL_NEW: std::cell::Cell<UiPalette> = const { std::cell::Cell::new(UiPalette::default_dark()) };
}

fn ui_pal() -> UiPalette {
    UI_PAL.with(|p| p.get())
}

fn ui_pal_new() -> UiPalette {
    UI_PAL_NEW.with(|p| p.get())
}

fn clip_poly_to_rect(poly: &[Pos2], rect: Rect, corner_r: f32) -> Vec<Pos2> {
    fn clip_edge(pts: Vec<Pos2>, inside: impl Fn(Pos2) -> bool, intersect: impl Fn(Pos2, Pos2) -> Pos2) -> Vec<Pos2> {
        let mut out = Vec::with_capacity(pts.len() + 2);
        if pts.is_empty() {
            return out;
        }
        let Some(&last_pt) = pts.last() else {
            return out;
        };
        let mut prev = last_pt;
        let mut prev_in = inside(prev);
        for &cur in &pts {
            let cur_in = inside(cur);
            if cur_in {
                if !prev_in {
                    out.push(intersect(prev, cur));
                }
                out.push(cur);
            } else if prev_in {
                out.push(intersect(prev, cur));
            }
            prev = cur;
            prev_in = cur_in;
        }
        out
    }
    fn clip_halfplane(pts: Vec<Pos2>, nx: f32, ny: f32, c: f32) -> Vec<Pos2> {
        clip_edge(
            pts,
            |p| nx * p.x + ny * p.y >= c,
            |a, b| {
                let da = nx * a.x + ny * a.y - c;
                let db = nx * b.x + ny * b.y - c;
                let t = da / (da - db);
                Pos2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
            },
        )
    }
    let mut pts = poly.to_vec();
    pts = clip_halfplane(pts, 1.0, 0.0, rect.left());
    pts = clip_halfplane(pts, -1.0, 0.0, -rect.right());
    pts = clip_halfplane(pts, 0.0, 1.0, rect.top());
    pts = clip_halfplane(pts, 0.0, -1.0, -rect.bottom());
    if corner_r > 0.5 {
        let cr = corner_r
            .min(rect.width() * 0.5)
            .min(rect.height() * 0.5);
        let tl = (rect.left() + cr, rect.top() + cr);
        let tr = (rect.right() - cr, rect.top() + cr);
        let bl = (rect.left() + cr, rect.bottom() - cr);
        let br = (rect.right() - cr, rect.bottom() - cr);
        for k in 1..=12 {
            let theta = (k as f32 / 13.0) * std::f32::consts::FRAC_PI_2;
            let (ct, st) = (theta.cos(), theta.sin());
            pts = clip_halfplane(pts, ct, st, tl.0 * ct + tl.1 * st - cr);
            pts = clip_halfplane(pts, -ct, st, -tr.0 * ct + tr.1 * st - cr);
            pts = clip_halfplane(pts, ct, -st, bl.0 * ct - bl.1 * st - cr);
            pts = clip_halfplane(pts, -ct, -st, -br.0 * ct - br.1 * st - cr);
        }
    }
    pts
}

fn build_swept_panel_shapes(
    rect: Rect,
    old_fill: Color32,
    new_fill: Color32,
    corner_r: f32,
) -> Vec<Shape> {
    let Some((origin, radius, _, _)) = THEME_SWEEP.with(|c| c.get()) else {
        return vec![Shape::rect_filled(rect, Rounding::same(corner_r), old_fill)];
    };
    if old_fill == new_fill {
        return vec![Shape::rect_filled(rect, Rounding::same(corner_r), old_fill)];
    }
    let r = radius.max(1.0);
    let outer = [rect.left_top(), rect.right_top(), rect.left_bottom(), rect.right_bottom()]
        .into_iter()
        .map(|c| origin.distance(c))
        .fold(r + 10.0, f32::max)
        + 10.0;
    let segs = 64usize;
    let mut out = Vec::new();

    let circle_pts: Vec<Pos2> = (0..segs)
        .map(|i| {
            let ang = (i as f32 / segs as f32) * std::f32::consts::TAU;
            Pos2::new(origin.x + ang.cos() * r, origin.y + ang.sin() * r)
        })
        .collect();
    let clipped_in = clip_poly_to_rect(&circle_pts, rect, corner_r);
    if clipped_in.len() >= 3 {
        let mut mesh_in = egui::Mesh::default();
        for &pt in &clipped_in {
            mesh_in.colored_vertex(pt, new_fill);
        }
        for i in 1..clipped_in.len() - 1 {
            mesh_in.add_triangle(0, i as u32, (i + 1) as u32);
        }
        out.push(Shape::mesh(mesh_in));
    }

    if outer > r {
        let mut mesh_out = egui::Mesh::default();
        for i in 0..segs {
            let a0 = (i as f32 / segs as f32) * std::f32::consts::TAU;
            let a1 = ((i + 1) as f32 / segs as f32) * std::f32::consts::TAU;
            let quad = [
                Pos2::new(origin.x + a0.cos() * r, origin.y + a0.sin() * r),
                Pos2::new(origin.x + a0.cos() * outer, origin.y + a0.sin() * outer),
                Pos2::new(origin.x + a1.cos() * outer, origin.y + a1.sin() * outer),
                Pos2::new(origin.x + a1.cos() * r, origin.y + a1.sin() * r),
            ];
            let clipped = clip_poly_to_rect(&quad, rect, corner_r);
            if clipped.len() >= 3 {
                let base = mesh_out.vertices.len() as u32;
                for &pt in &clipped {
                    mesh_out.colored_vertex(pt, old_fill);
                }
                for k in 1..clipped.len() - 1 {
                    mesh_out.add_triangle(base, base + k as u32, base + (k + 1) as u32);
                }
            }
        }
        if !mesh_out.indices.is_empty() {
            out.push(Shape::mesh(mesh_out));
        }
    }
    out
}

fn paint_swept_panel(painter: &egui::Painter, rect: Rect, old_fill: Color32, new_fill: Color32) {
    let p = painter.with_clip_rect(rect);
    for s in build_swept_panel_shapes(rect, old_fill, new_fill, 0.0) {
        p.add(s);
    }
}

fn paint_swept_rounded_rect(
    painter: &egui::Painter,
    rect: Rect,
    corner_r: f32,
    old_fill: Color32,
    new_fill: Color32,
    stroke: Stroke,
) {
    let p = painter.with_clip_rect(rect);
    for s in build_swept_panel_shapes(rect, old_fill, new_fill, corner_r) {
        p.add(s);
    }
    if stroke.width > 0.0 && stroke.color.a() > 0 {
        painter.rect_stroke(rect, Rounding::same(corner_r), stroke);
    }
}

fn paint_swept_pill_box(
    painter: &egui::Painter,
    rect: Rect,
    corner_r: f32,
    hovered: bool,
    active_border: bool,
) {
    let old_fill = if hovered { card_hover() } else { pill_bg() };
    let new_pal = ui_pal_new();
    let new_fill = if hovered { new_pal.card_hover } else { new_pal.pill_bg };
    let old_border = if active_border { border_bright() } else { border_col() };
    let new_border = if active_border { new_pal.border_bright } else { new_pal.border };
    let border = if let Some((origin, radius, _, _)) = THEME_SWEEP.with(|c| c.get()) {
        let dist = rect.center().distance(origin);
        let blend = ((radius - dist) * 0.5).clamp(0.0, 1.0);
        lerp_color(old_border, new_border, blend)
    } else {
        old_border
    };
    paint_swept_rounded_rect(painter, rect, corner_r, old_fill, new_fill, Stroke::new(1.0_f32, border));
}
fn bar_bg() -> Color32 { ui_pal().bar_bg }
fn sidebar_bg() -> Color32 { ui_pal().sidebar_bg }
fn card_bg() -> Color32 { ui_pal().card_bg }
fn card_hover() -> Color32 { ui_pal().card_hover }
fn pill_bg() -> Color32 { ui_pal().pill_bg }
fn popover_bg() -> Color32 { ui_pal().popover_bg }
fn border_col() -> Color32 { ui_pal().border }
fn border_bright() -> Color32 { ui_pal().border_bright }
fn icon_box_bg() -> Color32 { ui_pal().icon_box_bg }
fn divider_col() -> Color32 { ui_pal().divider_col }
fn track_bg() -> Color32 { ui_pal().track_bg }
fn nav_hover_bg() -> Color32 { ui_pal().nav_hover_bg }
fn card_frameless() -> bool { ui_pal().card_frameless }

fn contrasting_fg(bg: Color32) -> Color32 {
    let lum = (bg.r() as u32 * 299 + bg.g() as u32 * 587 + bg.b() as u32 * 114) / 1000;
    if lum > 175 {
        Color32::from_rgb(18, 18, 20)
    } else {
        Color32::WHITE
    }
}

const REWIND_PRIMARY: Color32 = Color32::from_rgb(244, 244, 246);
const REWIND_MUTED: Color32 = Color32::from_rgb(161, 161, 170);
const REWIND_DIM: Color32 = Color32::from_rgb(138, 138, 148);
const MEDAL_CANVAS: Color32 = Color32::from_rgb(0x00, 0x00, 0x00);
const MEDAL_BAR_BG: Color32 = Color32::from_rgb(0x16, 0x16, 0x17);
const MEDAL_DIVIDER: Color32 = Color32::from_rgb(0x28, 0x28, 0x29);
const MEDAL_LIB_DIVIDER: Color32 = Color32::TRANSPARENT;
const MEDAL_PRIMARY: Color32 = Color32::from_rgb(255, 255, 255);
const MEDAL_MUTED: Color32 = Color32::from_rgb(0xB3, 0xB1, 0xB6);
const MEDAL_DIM: Color32 = Color32::from_rgb(0x8E, 0x8E, 0x8E);
const MEDAL_TOP_SECONDARY: Color32 = Color32::from_rgb(0xB3, 0xB1, 0xB6);
const MEDAL_RAIL_INACTIVE: Color32 = Color32::from_rgb(0xB3, 0xB1, 0xB6);
const MEDAL_ARROW: Color32 = Color32::from_rgb(0x58, 0x58, 0x58);
const MEDAL_FILTER_LABEL: Color32 = Color32::from_rgb(0x8E, 0x8E, 0x8E);
const MEDAL_TILE_BG: Color32 = Color32::from_rgb(0x1F, 0x1F, 0x20);
const MEDAL_TILE_RIM: Color32 = Color32::from_rgba_premultiplied(40, 40, 40, 40);
const MEDAL_KEYCAP_BG: Color32 = Color32::from_rgb(0x1F, 0x1F, 0x20);
const MEDAL_KEYCAP_BORDER: Color32 = Color32::from_rgb(0x1F, 0x1F, 0x20);
const MEDAL_SEG_BG: Color32 = Color32::from_rgb(0x1F, 0x1F, 0x20);
const MEDAL_SEG_BORDER: Color32 = Color32::from_rgb(0x3B, 0x3B, 0x3C);
const MEDAL_SEG_ACTIVE: Color32 = Color32::from_rgb(0x3F, 0x3F, 0x40);
const STAR_GOLD: Color32 = Color32::from_rgb(250, 204, 21);
const REPLAY_GREEN: Color32 = Color32::from_rgb(52, 211, 153);

fn text_primary() -> Color32 {
    if is_medal_theme() { MEDAL_PRIMARY } else { REWIND_PRIMARY }
}

fn text_muted() -> Color32 {
    if is_medal_theme() { MEDAL_MUTED } else { REWIND_MUTED }
}

fn text_dim() -> Color32 {
    if is_medal_theme() { MEDAL_DIM } else { REWIND_DIM }
}

fn replay_status_color() -> Color32 {
    if is_medal_theme() { text_primary() } else { REPLAY_GREEN }
}

struct PopoverLayout {
    anchor: Option<Rect>,
    toggled_this_frame: bool,
}

thread_local! {
    static UI_LANG: std::cell::Cell<rewind::config::AppLanguage> =
        const { std::cell::Cell::new(rewind::config::AppLanguage::English) };
    static UI_THEME: std::cell::Cell<UiTheme> = const { std::cell::Cell::new(UiTheme::Rewind) };
}

fn ui_theme() -> UiTheme {
    UI_THEME.with(|cell| cell.get())
}

fn is_medal_theme() -> bool {
    ui_theme() == UiTheme::Medal
}

thread_local! {
    static MEDAL_SEMIBOLD_FAMILY: std::sync::Arc<str> = std::sync::Arc::from("segoe_semibold");
}

fn medal_semibold(size: f32) -> FontId {
    FontId::new(
        size,
        egui::FontFamily::Name(MEDAL_SEMIBOLD_FAMILY.with(|f| f.clone())),
    )
}

fn ui_semibold(size: f32) -> FontId {
    medal_semibold(size)
}

fn set_ui_lang(lang: rewind::config::AppLanguage) {
    UI_LANG.with(|cell| cell.set(lang));
}

fn ui_lang() -> rewind::config::AppLanguage {
    UI_LANG.with(|cell| cell.get())
}

fn friendly_clip_title(raw: &str, game: &str) -> String {
    let raw_prefix = format!("{game} Clip ");
    if raw.starts_with(&raw_prefix)
        && raw[raw_prefix.len()..]
            .chars()
            .all(|c| c.is_ascii_digit() || c == '_')
    {
        format!("{game} Clip")
    } else {
        raw.to_owned()
    }
}

fn tr_ui(s: &str) -> &str {
    rewind::i18n::tr_dyn(ui_lang(), s)
}

/// Non-blocking warning shown when a size-capped export is long enough to
/// lose resolution/fps. The export still runs; this just tells the user what
/// to expect.
fn export_long_clip_warning(
    clip: &ClipRecord,
    duration_secs: f32,
    preset: rewind::transcoder::ExportPreset,
) -> Option<String> {
    let limit = preset.target_bytes?;
    if duration_secs <= 60.5 {
        return None;
    }
    let plan = rewind::transcoder::preview_export_plan(
        preset,
        clip.width,
        clip.height,
        clip.fps,
        duration_secs,
        true,
    );
    let reduced = (clip.height > 0 && plan.height < clip.height)
        || (clip.fps > 0 && plan.fps < clip.fps);
    if !reduced {
        return None;
    }
    Some(format!(
        "{} {}p{}: {} ({} MB).",
        tr_ui("Longer clips export at reduced quality:"),
        plan.height,
        plan.fps,
        tr_ui("the encoder automatically fits the clip under the size cap"),
        limit / 1_000_000,
    ))
}

/// One-line predicted output for a preset, used in the export popover.
fn export_preview_text(
    preset: rewind::transcoder::ExportPreset,
    clip: &ClipRecord,
    duration_secs: f32,
) -> String {
    if !preset.requires_encode() {
        return format!(
            "{}×{} · {} fps · {}",
            clip.width,
            clip.height,
            clip.fps,
            tr_ui("Lossless remux, no re-encode")
        );
    }
    let plan = rewind::transcoder::preview_export_plan(
        preset,
        clip.width,
        clip.height,
        clip.fps,
        duration_secs.max(0.5),
        true,
    );
    let codec = if plan.prefer_hevc { "HEVC" } else { "H.264" };
    let mbps = plan.video_bps as f64 / 1_000_000.0;
    let est_mb = ((plan.video_bps as f64 / 8.0 + plan.audio_bytes_per_sec as f64)
        * duration_secs.max(0.5) as f64)
        / 1_000_000.0;
    format!(
        "{}×{} · {} fps · {codec} · {mbps:.1} Mbps · ≈{est_mb:.1} MB",
        plan.width, plan.height, plan.fps
    )
}

fn reveal_clip_with_toast(state: &mut RewindUiState, file_path: &str, _now_secs: f64) {
    let path = file_path.to_owned();
    let tx = state.reveal_tx.clone();
    std::thread::spawn(move || {
        let ok = rewind::win_ffi::reveal_in_explorer(&path);
        let _ = tx.send(ok);
    });
}

pub fn render_app(ctx: &egui::Context, state: &mut RewindUiState) {
    set_ui_lang(state.snapshot.config.language);
    if state.card_hover_id.is_some() {
        let seen = ctx.data(|d| {
            d.get_temp::<bool>(Id::new("medal_card_hover_seen"))
                .unwrap_or(false)
        });
        if !seen {
            state.card_hover_id = None;
            state.clear_card_preview();
        }
    }
    ctx.data_mut(|d| d.insert_temp(Id::new("medal_card_hover_seen"), false));
    let now_secs = ctx.input(|i| i.time);
    state.poll_background_ipc(ctx, now_secs);
    UI_THEME.with(|cell| cell.set(state.snapshot.config.ui_theme));
    let was_rebinding = state.rebind_target != RebindTarget::None;
    handle_ui_key_rebind(ctx, state, now_secs);
    if !ctx.wants_keyboard_input() && !was_rebinding {
        if ctx.input(|i| i.key_pressed(Key::F11)) {
            state.app_fullscreen = !state.app_fullscreen;
            set_active_window_borderless_fullscreen(state.app_fullscreen);
            state.viewport_fullscreen_applied = state.app_fullscreen;
        } else if ctx.input(|i| i.key_pressed(Key::Escape))
            && state.app_fullscreen
            && state.selected_clip_id.is_none()
            && !state.modal_editor_open
            && !state.show_import_modal
            && state.rename_modal_clip.is_none()
            && !state.show_close_recording_notice
            && state.clip_context_menu.is_none()
            && state.active_popup == ActivePopup::None
            && state.tour_step.is_none()
            && !state.force_onboarding_preview
            && state.snapshot.config.onboarding_completed
        {
            state.app_fullscreen = false;
            set_active_window_borderless_fullscreen(false);
            state.viewport_fullscreen_applied = false;
        }
    }
    if state.restarting_from_pid.is_some() {
        ctx.request_repaint();
    }

    if state.should_auto_close_now {
        state.allow_close_now = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
        return;
    }
    if ctx.input(|i| i.viewport().close_requested())
        && !state.allow_close_now
        && state.daemon_connected
        && (state.snapshot.replay_on || state.snapshot.recording_active)
        && !state.snapshot.config.suppress_recording_close_prompt
    {
        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        state.show_close_recording_notice = true;
    }
    if state.selected_clip_id.is_none() && !state.app_fullscreen && state.viewport_fullscreen_applied {
        set_active_window_borderless_fullscreen(false);
        state.viewport_fullscreen_applied = false;
    }

    let bg_pause = !ctx.input(|i| i.focused)
        || ctx.input(|i| i.viewport().minimized.unwrap_or(false))
        || state.selected_clip_id.is_some()
        || state.modal_editor_open
        || state.show_import_modal
        || state.rename_modal_clip.is_some()
        || state.force_onboarding_preview
        || (state.is_eco_active() && state.snapshot.recording_active);
    state.set_bg_video_paused(bg_pause);

    if let Some(new_rgb) = state.ensure_background_loaded(ctx) {
        if state.snapshot.config.auto_adjust_palette
            && state.snapshot.config.theme_accent_rgb() != Some(new_rgb)
        {
            state.snapshot.config.set_theme_accent_rgb(Some(new_rgb));
            state.push_config_update(now_secs);
        }
    }

    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let active_reveal = state.active_theme_reveal(ctx, now_secs);
    let pal_accent = active_reveal
        .as_ref()
        .map(|(_, _, old_ac, _, _)| *old_ac)
        .unwrap_or_else(|| accent.color());
    let build_pal = |ac: Color32| {
        if state.snapshot.config.ui_theme == UiTheme::Medal {
            UiPalette::medal_dark()
        } else if state.bg_texture.is_some() {
            let ambient = if state.snapshot.config.auto_adjust_palette {
                state
                    .bg_ambient_tint
                    .unwrap_or(Color32::from_rgb(16, 16, 18))
            } else {
                Color32::from_rgb(
                    (ac.r() / 8).max(10),
                    (ac.g() / 8).max(10),
                    (ac.b() / 8).max(10),
                )
            };
            UiPalette::from_ambient(ambient)
        } else {
            UiPalette::default_dark()
        }
    };
    UI_PAL.with(|p| p.set(build_pal(pal_accent)));
    UI_PAL_NEW.with(|p| p.set(build_pal(accent.color())));

    let flash_alpha = compute_clip_flash_alpha(ctx, state, now_secs);
    apply_apple_rounding(ctx);
    THEME_SWEEP.with(|cell| {
        cell.set(
            active_reveal
                .as_ref()
                .map(|(origin, r, old_ac, _, _)| (*origin, *r, *old_ac, accent.color())),
        );
    });
    state.ensure_app_icon_synced(ctx, accent.color());
    state.ensure_profile_avatar_loaded(ctx);
    let modal_opaque = state.selected_clip_id.is_some() && state.modal_fullscreen;
    if !modal_opaque {
        if is_medal_theme() {
            let rect = ctx.screen_rect();
            let bg_layer = ctx.layer_painter(egui::LayerId::background());
            let bg_layer = bg_layer.with_clip_rect(rect);
            bg_layer.rect_filled(rect, Rounding::ZERO, MEDAL_CANVAS);
            if state.bg_texture.is_some() {
                paint_fluent_background_reveal(
                    ctx,
                    accent.color(),
                    state.bg_texture.as_ref(),
                    state.bg_ambient_tint,
                    state.snapshot.config.background_brightness,
                    active_reveal
                        .as_ref()
                        .map(|(o, r, oa, ot, ob)| (*o, *r, *oa, ot.as_ref(), *ob)),
                );
                ctx.layer_painter(egui::LayerId::background())
                    .with_clip_rect(rect)
                    .rect_filled(
                        rect,
                        Rounding::ZERO,
                        Color32::from_rgba_unmultiplied(0, 0, 0, 205),
                    );
            }
        } else {
            paint_fluent_background_reveal(
                ctx,
                accent.color(),
                state.bg_texture.as_ref(),
                state.bg_ambient_tint,
                state.snapshot.config.background_brightness,
                active_reveal
                    .as_ref()
                    .map(|(o, r, oa, ot, ob)| (*o, *r, *oa, ot.as_ref(), *ob)),
            );
        }
    }

    let mut pop = PopoverLayout {
        anchor: None,
        toggled_this_frame: false,
    };

    let modal_blocking = state.selected_clip_id.is_some()
        || state.rename_modal_clip.is_some()
        || state.show_close_recording_notice
        || state.show_import_modal
        || !state.snapshot.config.onboarding_completed
        || state.force_onboarding_preview
        || state.tour_step.is_some();

    let topbar_blocking = state.edit_discard_prompt_open
        || state.trim_replace_confirm.is_some()
        || state.rename_modal_clip.is_some()
        || state.show_close_recording_notice
        || state.show_import_modal
        || !state.snapshot.config.onboarding_completed
        || state.force_onboarding_preview
        || state.tour_step.is_some();

    if !modal_opaque {
        render_top_bar(ctx, state, &mut pop, now_secs, flash_alpha, topbar_blocking);
        render_sidebar(ctx, state);
        if !topbar_blocking && state.selected_clip_id.is_some() {
            let screen = ctx.screen_rect();
            let bar_h = if is_medal_theme() { 44.0 } else { 48.0 };
            let side_w = if is_medal_theme() { 56.0 } else { 58.0 };
            let top_hit = Rect::from_min_max(
                screen.left_top(),
                Pos2::new((screen.right() - 112.0).max(screen.left()), screen.top() + bar_h),
            );
            let side_hit = Rect::from_min_max(
                Pos2::new(screen.left(), screen.top() + bar_h),
                Pos2::new(screen.left() + side_w, screen.bottom()),
            );
            let clicked_chrome = ctx.input(|i| {
                i.pointer.primary_clicked()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| top_hit.contains(p) || side_hit.contains(p))
            });
            if clicked_chrome {
                state.close_clip_modal();
            }
        }

        let skip_central_for_modal = state.selected_clip_id.is_some()
            && state.modal_blur_tex.is_some()
            && !state.modal_fullscreen
            && (is_medal_theme() || (now_secs - state.modal_opened_at) >= 0.22);

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(Color32::TRANSPARENT)
                    .inner_margin(if is_medal_theme() {
                        if state.active_tab == NavTab::Settings
                            || state.active_tab == NavTab::AllClips
                            || state.active_tab == NavTab::Favorites
                        {
                            Margin::ZERO
                        } else {
                            Margin {
                                left: 18.0,
                                right: 20.0,
                                top: 22.0,
                                bottom: 18.0,
                            }
                        }
                    } else {
                        Margin::symmetric(24.0, 18.0)
                    }),
            )
            .show(ctx, |ui| {
                if skip_central_for_modal {
                    return;
                }
                if modal_blocking {
                    ui.disable();
                }
                let prev_tab_id = Id::new("main_tab_prev");
                let prev_tab = ctx.data(|d| d.get_temp::<NavTab>(prev_tab_id));
                if prev_tab != Some(state.active_tab) {
                    ctx.data_mut(|d| {
                        d.insert_temp(prev_tab_id, state.active_tab);
                        for src in ["home_scroll", "library_scroll", "folders_scroll", "settings_scroll"] {
                            let sid = Id::new(("smooth_bounce_scroll", src));
                            d.remove::<BounceScrollState>(sid);
                        }
                    });
                }
                let tab_t = anim_open_progress(
                    ctx,
                    Id::new("main_tab_anim"),
                    state.active_tab as u64,
                    now_secs,
                    0.26,
                );
                let avail_r = ui.available_rect_before_wrap();
                let anim_r = avail_r.translate(Vec2::new(0.0, (1.0 - tab_t) * 14.0));
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(anim_r), |ui| {
                    ui.set_opacity(tab_t);
                    match state.active_tab {
                        NavTab::Home => render_home(ui, state, &mut pop, now_secs),
                        NavTab::AllClips | NavTab::Favorites => render_library(ui, state, &mut pop, now_secs),
                        NavTab::Folders => render_folders(ui, state),
                        NavTab::Settings => render_settings(ui, state, &mut pop, now_secs),
                    }
                });
            });
    }

    if state.selected_clip_id.is_some() {
        render_clip_modal(ctx, state, now_secs);
    } else if crate::gl_interop::has_active_ring() {
        let r = Rect::from_min_size(ctx.screen_rect().left_top(), Vec2::splat(2.0));
        ctx.layer_painter(egui::LayerId::new(
            Order::Background,
            Id::new("gl_ring_release"),
        ))
        .add(egui::PaintCallback {
            rect: r,
            callback: std::sync::Arc::new(eframe::egui_glow::CallbackFn::new(
                move |_info, painter| {
                    crate::gl_interop::release_ring_keep_device(painter.gl());
                },
            )),
        });
    }

    let popover_rect = if !modal_opaque {
        render_active_popover(ctx, state, pop.anchor, now_secs)
    } else {
        None
    };

    render_clip_context_menu(ctx, state, now_secs);
    render_bulk_action_bar(ctx, state, now_secs, modal_blocking);
    render_rename_clip_modal(ctx, state, now_secs);
    render_close_notice_modal(ctx, state);
    render_undo_or_status_toast(ctx, state, now_secs, modal_blocking);
    render_encoder_capacity_alert(ctx, state);
    render_daemon_connecting_overlay(ctx, state, now_secs);
    render_mandatory_update_modal(ctx, state);
    render_import_modal(ctx, state, now_secs);
    render_onboarding_and_tour(ctx, state, now_secs);

    if !pop.toggled_this_frame && state.active_popup != ActivePopup::None {
        if pop.anchor.is_none() {
            state.active_popup = ActivePopup::None;
        } else {
            let esc_pressed = ctx.input(|i| i.key_pressed(Key::Escape));
            let clicked_outside = ctx.input(|i| {
                if !i.pointer.any_pressed() {
                    return false;
                }
                if let (Some(pos), Some(r)) = (i.pointer.interact_pos(), popover_rect) {
                    !r.contains(pos)
                } else {
                    true
                }
            });
            if esc_pressed || clicked_outside {
                state.active_popup = ActivePopup::None;
            }
        }
    }

    if ctx.input(|i| i.focused) && !state.is_eco_active() {
        let fps_id = Id::new("ui_vsync_fps_meter");
        let (win_start, frames, last_fps, last_hz, logged) = ctx.data(|d| {
            d.get_temp::<(f64, u32, f32, u32, bool)>(fps_id)
                .unwrap_or((now_secs, 0, 0.0, 0, false))
        });
        let next_frames = frames + 1;
        let elapsed = now_secs - win_start;
        if elapsed >= 0.6 {
            let fps = (next_frames as f64 / elapsed) as f32;
            let hz = rewind::win_ffi::display_refresh_hz();
            if !logged || hz != last_hz || (fps - last_fps).abs() >= 15.0 {
                rewind::log::info(
                    "ui",
                    &format!("vsync check: monitor={}Hz ui={:.1}fps", hz, fps),
                );
            }
            ctx.data_mut(|d| {
                d.insert_temp(fps_id, (now_secs, 0_u32, fps, hz, true));
            });
        } else {
            ctx.data_mut(|d| {
                d.insert_temp(fps_id, (win_start, next_frames, last_fps, last_hz, logged));
            });
        }
        ctx.request_repaint();
    }
}

fn apply_apple_rounding(ctx: &egui::Context) {
    if ctx.style().visuals.window_rounding == Rounding::same(12.0) {
        return;
    }
    ctx.style_mut(|s| {
        s.visuals.window_rounding = Rounding::same(12.0);
        s.visuals.menu_rounding = Rounding::same(10.0);
        s.visuals.widgets.noninteractive.rounding = Rounding::same(8.0);
        s.visuals.widgets.inactive.rounding = Rounding::same(8.0);
        s.visuals.widgets.hovered.rounding = Rounding::same(8.0);
        s.visuals.widgets.active.rounding = Rounding::same(8.0);
        s.visuals.widgets.open.rounding = Rounding::same(8.0);
        s.visuals.selection.stroke = Stroke::new(1.5_f32, Color32::from_rgb(244, 244, 246));
    });
}

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

fn ease_out_quint(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    let inv2 = inv * inv;
    1.0 - inv2 * inv2 * inv
}

fn ease_out_back_subtle(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let s = 0.72_f32;
    let u = t - 1.0;
    1.0 + (s + 1.0) * u * u * u + s * u * u
}

fn anim_open_progress(ctx: &egui::Context, id: Id, key: u64, now_secs: f64, duration: f32) -> f32 {
    let (prev_key, started_at) = ctx.data_mut(|d| {
        let entry = d.get_temp_mut_or_insert_with(id, || (key, now_secs));
        if entry.0 != key {
            *entry = (key, now_secs);
        }
        *entry
    });
    let _ = prev_key;
    let raw = ((now_secs - started_at) as f32 / duration).clamp(0.0, 1.0);
    if raw < 1.0 {
        ctx.request_repaint();
    }
    ease_out_quint(raw)
}

#[derive(Clone, Copy)]
struct BounceScrollState {
    target_y: f32,
    current_y: f32,
    overscroll: f32,
    last_max_y: f32,
    last_time: f64,
}

fn smooth_bounce_scroll(ui: &mut Ui, id_source: &str, add_contents: impl FnOnce(&mut Ui)) {
    let id = Id::new(("smooth_bounce_scroll", id_source));
    let now = ui.input(|i| i.time);
    let avail = ui.available_rect_before_wrap();
    let top_layer_is_base = ui
        .input(|i| i.pointer.hover_pos())
        .and_then(|p| ui.ctx().layer_id_at(p))
        .map(|l| matches!(l.order, Order::Background | Order::Middle))
        .unwrap_or(true);
    let hovered = ui.is_enabled() && top_layer_is_base && ui.rect_contains_pointer(avail);

    let mut s = ui.ctx().data_mut(|d| {
        d.get_temp::<BounceScrollState>(id).unwrap_or(BounceScrollState {
            target_y: 0.0,
            current_y: 0.0,
            overscroll: 0.0,
            last_max_y: 0.0,
            last_time: now,
        })
    });

    let dt = ((now - s.last_time) as f32).clamp(0.001, 0.05);
    s.last_time = now;

    let not_dragging_widget = ui.ctx().dragged_id().is_none();
    let on_scrollbar = ui.input(|i| {
        i.pointer
            .hover_pos()
            .or_else(|| i.pointer.interact_pos())
            .is_some_and(|p| p.x >= avail.right() - 22.0)
    });
    let (wheel_y, drag_y, pointer_down) = if hovered {
        ui.input(|i| {
            let down = i.pointer.primary_down() && not_dragging_widget && !on_scrollbar;
            let dy = if down { i.pointer.delta().y } else { 0.0 };
            let wy = if i.raw_scroll_delta.y.abs() > 0.01 {
                i.raw_scroll_delta.y
            } else {
                i.smooth_scroll_delta.y
            };
            (wy, dy, down)
        })
    } else {
        (0.0, 0.0, false)
    };
    let scroll_delta = wheel_y * 1.35 + drag_y;
    if scroll_delta.abs() > 0.01 {
        if wheel_y.abs() > 0.01 {
            ui.ctx().input_mut(|i| {
                i.raw_scroll_delta.y = 0.0;
                i.smooth_scroll_delta.y = 0.0;
            });
        }
        s.target_y -= scroll_delta;
        if s.target_y < 0.0 {
            let excess = -s.target_y;
            s.target_y = 0.0;
            s.overscroll = (s.overscroll + excess * 0.35).min(48.0);
        } else if s.target_y > s.last_max_y {
            let excess = s.target_y - s.last_max_y;
            s.target_y = s.last_max_y;
            s.overscroll = (s.overscroll - excess * 0.35).max(-48.0);
        }
    }

    let k = 1.0 - (-22.0 * dt).exp();
    s.current_y += (s.target_y - s.current_y) * k;
    if !pointer_down {
        s.overscroll *= (-14.0 * dt).exp();
    }
    if s.overscroll.abs() < 0.05 {
        s.overscroll = 0.0;
    }

    let scroll_offset = s.current_y.clamp(0.0, s.last_max_y) + (-s.overscroll).max(0.0);
    let prev_scroll_style = ui.style().spacing.scroll;
    ui.style_mut().spacing.scroll.floating_width = 5.0;
    ui.style_mut().spacing.scroll.bar_width = 10.0;
    ui.style_mut().spacing.scroll.handle_min_length = 32.0;
    let out = egui::ScrollArea::vertical()
        .id_salt(id_source)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
        .auto_shrink([false, false])
        .vertical_scroll_offset(scroll_offset)
        .show(ui, |ui| {
            ui.vertical(|ui| {
                if s.overscroll > 0.2 {
                    ui.add_space(s.overscroll);
                }
                add_contents(ui);
                if s.overscroll < -0.2 {
                    ui.add_space(-s.overscroll);
                }
            });
        });
    ui.style_mut().spacing.scroll = prev_scroll_style;

    let max_y = (out.content_size.y - s.overscroll.abs() - out.inner_rect.height()).max(0.0);
    let egui_y = out.state.offset.y;
    if (egui_y - scroll_offset).abs() > 0.5 && wheel_y.abs() <= 0.01 {
        let synced = egui_y.clamp(0.0, max_y);
        s.target_y = synced;
        s.current_y = synced;
        s.overscroll = 0.0;
    }
    s.last_max_y = max_y;
    s.target_y = s.target_y.clamp(0.0, max_y);
    s.current_y = s.current_y.clamp(0.0, max_y);

    if (s.target_y - s.current_y).abs() > 0.2 || s.overscroll.abs() > 0.2 {
        ui.ctx().request_repaint();
    }

    ui.ctx().data_mut(|d| d.insert_temp(id, s));
}

fn handle_ui_key_rebind(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    if state.rebind_target == RebindTarget::None {
        return;
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(16));
    if let Some(combo) = rewind::win_ffi::poll_pressed_hotkey_combo() {
        state.apply_rebind(combo, now_secs);
        return;
    }
    let mut captured: Option<String> = None;
    let mut disable_hotkey = false;
    ctx.input(|i| {
        if i.key_pressed(Key::Escape) {
            disable_hotkey = true;
            return;
        }
        for ev in &i.events {
            if let egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = ev
            {
                if let Some(kname) = key_display_name(*key) {
                    let mut parts = Vec::new();
                    if modifiers.ctrl {
                        parts.push("Ctrl");
                    }
                    if modifiers.alt {
                        parts.push("Alt");
                    }
                    if modifiers.shift {
                        parts.push("Shift");
                    }
                    parts.push(kname);
                    captured = Some(parts.join("+"));
                    break;
                }
            }
        }
    });
    if disable_hotkey {
        state.apply_rebind("None".to_owned(), now_secs);
    } else if let Some(combo) = captured {
        state.apply_rebind(combo, now_secs);
    }
}

fn key_display_name(key: Key) -> Option<&'static str> {
    Some(match key {
        Key::F1 => "F1",
        Key::F2 => "F2",
        Key::F3 => "F3",
        Key::F4 => "F4",
        Key::F5 => "F5",
        Key::F6 => "F6",
        Key::F7 => "F7",
        Key::F8 => "F8",
        Key::F9 => "F9",
        Key::F10 => "F10",
        Key::F11 => "F11",
        Key::F12 => "F12",
        Key::F13 => "F13",
        Key::F14 => "F14",
        Key::F15 => "F15",
        Key::F16 => "F16",
        Key::F17 => "F17",
        Key::F18 => "F18",
        Key::F19 => "F19",
        Key::F20 => "F20",
        Key::F21 => "F21",
        Key::F22 => "F22",
        Key::F23 => "F23",
        Key::F24 => "F24",
        Key::A => "A",
        Key::B => "B",
        Key::C => "C",
        Key::D => "D",
        Key::E => "E",
        Key::F => "F",
        Key::G => "G",
        Key::H => "H",
        Key::I => "I",
        Key::J => "J",
        Key::K => "K",
        Key::L => "L",
        Key::M => "M",
        Key::N => "N",
        Key::O => "O",
        Key::P => "P",
        Key::Q => "Q",
        Key::R => "R",
        Key::S => "S",
        Key::T => "T",
        Key::U => "U",
        Key::V => "V",
        Key::W => "W",
        Key::X => "X",
        Key::Y => "Y",
        Key::Z => "Z",
        Key::Num0 => "0",
        Key::Num1 => "1",
        Key::Num2 => "2",
        Key::Num3 => "3",
        Key::Num4 => "4",
        Key::Num5 => "5",
        Key::Num6 => "6",
        Key::Num7 => "7",
        Key::Num8 => "8",
        Key::Num9 => "9",
        Key::Space => "Space",
        Key::Tab => "Tab",
        Key::Enter => "Enter",
        Key::Backspace => "Backspace",
        Key::Insert => "Insert",
        Key::Delete => "Delete",
        Key::Home => "Home",
        Key::End => "End",
        Key::PageUp => "PageUp",
        Key::PageDown => "PageDown",
        Key::ArrowUp => "Up",
        Key::ArrowDown => "Down",
        Key::ArrowLeft => "Left",
        Key::ArrowRight => "Right",
        Key::Minus => "-",
        Key::Equals => "=",
        Key::Plus => "Plus",
        Key::OpenBracket => "[",
        Key::CloseBracket => "]",
        Key::Backslash => "\\",
        Key::Semicolon => ";",
        Key::Quote => "'",
        Key::Comma => ",",
        Key::Period => ".",
        Key::Slash => "/",
        Key::Backtick => "`",
        _ => return None,
    })
}

fn render_top_bar(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    pop: &mut PopoverLayout,
    now_secs: f64,
    flash_alpha: f32,
    modal_blocking: bool,
) {
    if is_medal_theme() {
        render_top_bar_medal(ctx, state, pop, now_secs, modal_blocking);
        return;
    }
    let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let medal = is_medal_theme();
    let bar_border = lerp_color(
        border_col(),
        accent.color(),
        flash_alpha * 0.55,
    );

    let bar_frame = if medal {
        egui::Frame::none()
            .fill(MEDAL_BAR_BG)
            .stroke(Stroke::NONE)
            .inner_margin(Margin::symmetric(12.0, 4.0))
    } else {
        egui::Frame::none()
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE)
            .inner_margin(Margin::symmetric(14.0, 7.0))
    };

    egui::TopBottomPanel::top("top_command_bar")
        .exact_height(if medal { 40.0 } else { 48.0 })
        .frame(bar_frame)
        .show(ctx, |ui| {
            if medal {
                let clip = ui.clip_rect();
                ui.painter().line_segment(
                    [
                        Pos2::new(clip.left(), clip.bottom() - 0.5),
                        Pos2::new(clip.right(), clip.bottom() - 0.5),
                    ],
                    Stroke::new(1.0_f32, MEDAL_DIVIDER),
                );
            } else {
                let clip = ui.clip_rect();
                paint_swept_panel(ui.painter(), clip, bar_bg(), ui_pal_new().bar_bg);
                ui.painter().line_segment(
                    [
                        Pos2::new(clip.left(), clip.bottom() - 0.5),
                        Pos2::new(clip.right(), clip.bottom() - 0.5),
                    ],
                    Stroke::new(1.0_f32, bar_border),
                );
            }
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;

                let (logo_rect, logo_resp) =
                    ui.allocate_exact_size(Vec2::splat(if medal { 24.0 } else { 30.0 }), Sense::click());
                if let Some(tex) = &state.app_icon_texture {
                    ui.painter().image(
                        tex.id(),
                        logo_rect,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
                if logo_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() && !modal_blocking {
                    if state.selected_clip_id.is_some() {
                        state.close_clip_modal();
                    }
                    state.navigate(NavTab::Home);
                }

                let can_back = state.selected_clip_id.is_some() || state.can_go_back();
                let back_resp = icon_button(
                    ui,
                    Vec2::splat(24.0),
                    UiIcon::ChevronLeft,
                    if medal {
                        if can_back { text_muted() } else { text_dim().gamma_multiply(0.55) }
                    } else if can_back {
                        text_primary()
                    } else {
                        text_dim()
                    },
                    Color32::TRANSPARENT,
                    can_back,
                );
                if can_back && back_resp.clicked() && !modal_blocking {
                    if state.selected_clip_id.is_some() {
                        state.close_clip_modal();
                    } else {
                        state.go_back();
                    }
                }

                let fwd_resp = icon_button(
                    ui,
                    Vec2::splat(24.0),
                    UiIcon::ChevronRight,
                    if medal {
                        if state.can_go_forward() { text_muted() } else { text_dim().gamma_multiply(0.55) }
                    } else if state.can_go_forward() {
                        text_primary()
                    } else {
                        text_dim()
                    },
                    Color32::TRANSPARENT,
                    state.can_go_forward(),
                );
                if state.can_go_forward() && fwd_resp.clicked() && !modal_blocking {
                    if state.selected_clip_id.is_some() {
                        state.close_clip_modal();
                    }
                    state.go_forward();
                }

                let (source_text, dot_color) = if state.restarting_from_pid.is_some() {
                    (
                        tr_ui("Restarting Daemon...").to_owned(),
                        Color32::from_rgb(96, 107, 126),
                    )
                } else if let Some(game) = &state.snapshot.active_game {
                    let st = tr_ui(if state.snapshot.replay_on { "Ready" } else { "Paused" });
                    let col = if state.snapshot.replay_on {
                        replay_status_color()
                    } else {
                        Color32::from_rgb(138, 148, 166)
                    };
                    (format!("{game}  •  {st}"), col)
                } else if let Some(manual) = &state.snapshot.manual_source {
                    let st = tr_ui(if state.snapshot.replay_on { "Ready" } else { "Paused" });
                    let manual_lbl = if manual.eq_ignore_ascii_case("Desktop") {
                        tr_ui("Desktop")
                    } else {
                        manual.as_str()
                    };
                    let col = if state.snapshot.replay_on {
                        replay_status_color()
                    } else {
                        Color32::from_rgb(138, 148, 166)
                    };
                    (format!("{manual_lbl}  •  {st}"), col)
                } else {
                    (
                        tr_ui("Start Your Game To Record").to_owned(),
                        Color32::from_rgb(96, 107, 126),
                    )
                };

                let source_text = if medal
                    && state.restarting_from_pid.is_none()
                    && state.snapshot.active_game.is_none()
                    && state.snapshot.manual_source.is_none()
                {
                    tr_ui("Waiting For Game").to_owned()
                } else {
                    source_text
                };
                let source_display = truncate_text(&source_text, if medal { 32 } else { 24 });
                let (src_resp, src_rect) = if medal {
                    let measure = ui.painter().layout_no_wrap(
                        source_display.clone(),
                        FontId::proportional(13.0),
                        text_muted(),
                    );
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(measure.size().x + 32.0, 28.0), Sense::click());
                    let active_src = state.active_popup == ActivePopup::CaptureSource;
                    let hot_src = active_src || resp.hovered();
                    if hot_src {
                        ui.painter().rect_filled(rect, Rounding::same(7.0), card_bg());
                    }
                    let src_icon = Rect::from_center_size(
                        Pos2::new(rect.left() + 12.0, rect.center().y),
                        Vec2::splat(13.0),
                    );
                    paint_icon(
                        ui.painter(),
                        src_icon,
                        UiIcon::Monitor,
                        if hot_src { text_primary() } else { text_muted() },
                    );
                    ui.painter().text(
                        Pos2::new(rect.left() + 24.0, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        &source_display,
                        FontId::proportional(13.0),
                        if hot_src { text_primary() } else { text_muted() },
                    );
                    (resp, rect)
                } else {
                    let resp = dropdown_pill(
                        ui,
                        &source_display,
                        Some(dot_color),
                        None,
                        state.active_popup == ActivePopup::CaptureSource,
                        148.0,
                    );
                    let rect = resp.rect;
                    (resp, rect)
                };
                let src_raw_click = !modal_blocking
                    && ui.input(|i| {
                        i.pointer.any_click()
                            && i.pointer.interact_pos().is_some_and(|p| src_rect.contains(p))
                    });
                if src_resp.clicked() || src_raw_click {
                    rewind::log::info(
                        "ui",
                        &format!(
                            "topbar click src={} pill={:?} ptr={:?}",
                            state.active_popup == ActivePopup::CaptureSource,
                            src_rect,
                            ctx.input(|i| i.pointer.interact_pos())
                        ),
                    );
                    state.toggle_popup(ActivePopup::CaptureSource);
                    pop.toggled_this_frame = true;
                }
                if state.active_popup == ActivePopup::CaptureSource {
                    pop.anchor = Some(src_rect);
                }

                let clip_label = state.snapshot.config.clip_length.short_label();
                let hotkey_str =
                    rewind::win_ffi::hotkey_display_label(&state.snapshot.config.hotkey_save_clip);
                let (save_clicked, len_clicked, split_rect) = split_clip_pill(
                    ui,
                    clip_label,
                    &hotkey_str,
                    state.active_popup == ActivePopup::ClipLength,
                    accent.color(),
                    flash_alpha,
                );
                let len_raw_click = !modal_blocking
                    && !save_clicked
                    && ui.input(|i| {
                        i.pointer.any_click()
                            && i.pointer.interact_pos().is_some_and(|p| split_rect.contains(p))
                    });
                if save_clicked {
                    state.dispatch_ipc(IpcRequest::SaveClipNow, now_secs);
                }
                if len_clicked || len_raw_click {
                    rewind::log::info(
                        "ui",
                        &format!(
                            "topbar click len={} pill={:?} ptr={:?}",
                            state.active_popup == ActivePopup::ClipLength,
                            split_rect,
                            ctx.input(|i| i.pointer.interact_pos())
                        ),
                    );
                    state.toggle_popup(ActivePopup::ClipLength);
                    pop.toggled_this_frame = true;
                }
                if state.active_popup == ActivePopup::ClipLength {
                    pop.anchor = Some(split_rect);
                }

                let qual_label = state.snapshot.config.top_bar_quality_label();
                let qual_resp = dropdown_pill(
                    ui,
                    &qual_label,
                    None,
                    None,
                    state.active_popup == ActivePopup::VideoQuality,
                    104.0,
                );
                let qual_rect = qual_resp.rect;
                let qual_raw_click = !modal_blocking
                    && ui.input(|i| {
                        i.pointer.primary_clicked()
                            && i.pointer.interact_pos().is_some_and(|p| qual_rect.contains(p))
                    });
                if qual_resp.clicked() || qual_raw_click {
                    rewind::log::info(
                        "ui",
                        &format!(
                            "topbar click qual={} pill={:?} ptr={:?}",
                            state.active_popup == ActivePopup::VideoQuality,
                            qual_rect,
                            ctx.input(|i| i.pointer.interact_pos())
                        ),
                    );
                    state.toggle_popup(ActivePopup::VideoQuality);
                    pop.toggled_this_frame = true;
                }
                if state.active_popup == ActivePopup::VideoQuality {
                    pop.anchor = Some(qual_rect);
                }

                let pills_right = qual_rect.right();
                let pill_row_top = qual_rect.top();
                let pill_row_bottom = qual_rect.bottom();

                let rec_active =
                    state.restarting_from_pid.is_none() && state.snapshot.recording_active;
                let rec_w_est = if rec_active { 92.0 } else { 58.0 };
                let right_cluster_w = if state.search_open { 548.0 } else { 408.0 } + rec_w_est;
                let drag_w = (ui.available_width() - right_cluster_w).max(0.0);
                let drag_resp = ui.allocate_response(Vec2::new(drag_w, 32.0), Sense::click_and_drag());
                if drag_resp.drag_started_by(egui::PointerButton::Primary) {
                    let on_pill_row = ctx
                        .input(|i| i.pointer.interact_pos())
                        .is_some_and(|p| {
                            p.x <= pills_right && p.y >= pill_row_top && p.y <= pill_row_bottom
                        });
                    if !on_pill_row {
                        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                    }
                }
                if drag_resp.double_clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_maximized));
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;

                    let close_resp = window_ctrl_button(ui, UiIcon::Close, true);
                    if close_resp.clicked() {
                        if state.daemon_connected
                            && (state.snapshot.replay_on || state.snapshot.recording_active)
                            && !state.snapshot.config.suppress_recording_close_prompt
                        {
                            state.show_close_recording_notice = true;
                        } else {
                            state.allow_close_now = true;
                            ctx.send_viewport_cmd(ViewportCommand::Close);
                        }
                    }
                    let max_resp = window_ctrl_button(ui, UiIcon::Maximize, false);
                    if max_resp.clicked() {
                        ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_maximized));
                    }
                    let min_resp = window_ctrl_button(ui, UiIcon::Minimize, false);
                    if min_resp.clicked() {
                        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                    }

                    ui.add_space(2.0);

                    let av_resp = avatar_button(
                        ui,
                        state.profile_avatar_texture.as_ref(),
                        state.active_popup == ActivePopup::Profile,
                        accent,
                    );
                    if av_resp.clicked() {
                        state.toggle_popup(ActivePopup::Profile);
                        pop.toggled_this_frame = true;
                    }
                    if state.active_popup == ActivePopup::Profile {
                        pop.anchor = Some(av_resp.rect);
                    }

                    let bell_active = state.active_popup == ActivePopup::Notifications;
                    let (bell_rect, bell_resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                    let bell_bg = if bell_active || bell_resp.hovered() {
                        pill_bg()
                    } else {
                        Color32::TRANSPARENT
                    };
                    ui.painter().rect_filled(bell_rect, Rounding::same(8.0), bell_bg);
                    if bell_active {
                        ui.painter().rect_stroke(
                            bell_rect,
                            Rounding::same(8.0),
                            Stroke::new(1.0_f32, border_bright()),
                        );
                    }
                    paint_icon(
                        ui.painter(),
                        bell_rect.shrink(6.0),
                        UiIcon::Bell,
                        if bell_active { text_primary() } else { text_muted() },
                    );
                    if bell_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        state.toggle_popup(ActivePopup::Notifications);
                        pop.toggled_this_frame = true;
                    }
                    if bell_active {
                        pop.anchor = Some(bell_rect);
                    }

                    let lang = state.snapshot.config.language;
                    let replay_on = state.restarting_from_pid.is_none() && state.snapshot.replay_on;
                    let replay_text = rewind::i18n::tr(
                        lang,
                        if replay_on { "Replay On" } else { "Replay Off" },
                    );
                    let replay_tw = ui
                        .painter()
                        .layout_no_wrap(
                            replay_text.to_owned(),
                            if medal { FontId::proportional(12.0) } else { ui_semibold(12.0) },
                            text_primary(),
                        )
                        .size()
                        .x;
                    let (r_rect, r_resp) = ui.allocate_exact_size(
                        Vec2::new((replay_tw + 34.0).max(96.0), 28.0),
                        Sense::click(),
                    );
                    let (r_bg, r_border, r_dot, r_fg) = if medal {
                        if replay_on {
                            (icon_box_bg(), border_bright(), text_primary(), text_primary())
                        } else {
                            (
                                if r_resp.hovered() { card_hover() } else { pill_bg() },
                                border_col(),
                                text_dim(),
                                text_muted(),
                            )
                        }
                    } else if replay_on {
                        (
                            Color32::from_rgba_unmultiplied(16, 185, 129, if r_resp.hovered() { 42 } else { 28 }),
                            Color32::from_rgba_unmultiplied(52, 211, 153, 86),
                            REPLAY_GREEN,
                            Color32::from_rgb(167, 243, 208),
                        )
                    } else {
                        (
                            if r_resp.hovered() { card_hover() } else { pill_bg() },
                            if r_resp.hovered() { border_bright() } else { border_col() },
                            text_dim(),
                            text_muted(),
                        )
                    };
                    let top_pill_r = if medal { 7.0 } else { 8.0 };
                    ui.painter().rect_filled(r_rect, Rounding::same(top_pill_r), r_bg);
                    ui.painter()
                        .rect_stroke(r_rect, Rounding::same(top_pill_r), Stroke::new(1.0_f32, r_border));
                    ui.painter()
                        .circle_filled(Pos2::new(r_rect.left() + 13.0, r_rect.center().y), 3.2, r_dot);
                    ui.painter().text(
                        Pos2::new(r_rect.left() + 23.0, r_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        replay_text,
                        if medal { FontId::proportional(12.0) } else { ui_semibold(12.0) },
                        r_fg,
                    );
                    if r_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        state.dispatch_ipc(IpcRequest::SetReplay(!replay_on), now_secs);
                    }

                    let rec_active =
                        state.restarting_from_pid.is_none() && state.snapshot.recording_active;
                    let rec_secs = state.snapshot.recording_elapsed_secs;
                    let rec_text = if rec_active {
                        format!("{} {:02}:{:02}", tr_ui("Stop"), rec_secs / 60, rec_secs % 60)
                    } else {
                        tr_ui("Rec").to_owned()
                    };
                    let rec_tw = ui
                        .painter()
                        .layout_no_wrap(rec_text.clone(), ui_semibold(12.0), text_primary())
                        .size()
                        .x;
                    let rec_w = (rec_tw + 28.0).max(if rec_active { 92.0 } else { 58.0 });
                    let (rec_rect, rec_resp) =
                        ui.allocate_exact_size(Vec2::new(rec_w, 28.0), Sense::click());
                    let (rec_bg, rec_border, rec_dot, rec_fg) = if medal {
                        if rec_active {
                            (icon_box_bg(), border_bright(), text_primary(), text_primary())
                        } else {
                            (
                                if rec_resp.hovered() { card_hover() } else { pill_bg() },
                                border_col(),
                                text_muted(),
                                text_primary(),
                            )
                        }
                    } else if rec_active {
                        (
                            Color32::from_rgba_unmultiplied(239, 68, 68, if rec_resp.hovered() { 48 } else { 34 }),
                            Color32::from_rgba_unmultiplied(248, 113, 113, 110),
                            Color32::from_rgb(248, 113, 113),
                            Color32::from_rgb(254, 202, 202),
                        )
                    } else {
                        (
                            if rec_resp.hovered() {
                                card_hover()
                            } else {
                                pill_bg()
                            },
                            if rec_resp.hovered() { border_bright() } else { border_col() },
                            Color32::from_rgb(239, 68, 68),
                            text_primary(),
                        )
                    };
                    let rec_pill_r = if medal { 7.0 } else { 8.0 };
                    ui.painter().rect_filled(rec_rect, Rounding::same(rec_pill_r), rec_bg);
                    ui.painter().rect_stroke(
                        rec_rect,
                        Rounding::same(rec_pill_r),
                        Stroke::new(1.0_f32, rec_border),
                    );
                    ui.painter().circle_filled(
                        Pos2::new(rec_rect.left() + 12.0, rec_rect.center().y),
                        3.4,
                        rec_dot,
                    );
                    ui.painter().text(
                        Pos2::new(rec_rect.left() + 21.0, rec_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        &rec_text,
                        if medal { FontId::proportional(12.0) } else { ui_semibold(12.0) },
                        rec_fg,
                    );
                    if rec_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(tr_ui(if rec_active {
                            "Stop manual recording and save to library"
                        } else {
                            "Start manual recording (game or screen)"
                        }))
                        .clicked()
                    {
                        state.dispatch_ipc(IpcRequest::ToggleRecording, now_secs);
                    }

                    let mic_on = state.snapshot.config.mic_enabled;
                    let mic_text = tr_ui(if mic_on { "Mic On" } else { "Mic Muted" });
                    let mic_text_w = ui
                        .painter()
                        .layout_no_wrap(mic_text.to_owned(), FontId::proportional(12.0), text_primary())
                        .size()
                        .x;
                    let mic_w = (mic_text_w + 36.0).max(76.0);
                    let (mic_rect, mic_resp) =
                        ui.allocate_exact_size(Vec2::new(mic_w, 28.0), Sense::click());
                    mic_resp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, mic_text)
                    });
                    let (mic_bg, mic_border, mic_ic_col, mic_fg) = if medal {
                        if mic_on {
                            (
                                if mic_resp.hovered() { card_hover() } else { pill_bg() },
                                border_col(),
                                text_primary(),
                                text_primary(),
                            )
                        } else {
                            (
                                if mic_resp.hovered() { card_hover() } else { pill_bg() },
                                border_col(),
                                text_dim(),
                                text_muted(),
                            )
                        }
                    } else if mic_on {
                        (
                            if mic_resp.hovered() {
                                card_hover()
                            } else {
                                pill_bg()
                            },
                            if mic_resp.hovered() { border_bright() } else { border_col() },
                            REPLAY_GREEN,
                            text_primary(),
                        )
                    } else {
                        (
                            Color32::from_rgba_unmultiplied(239, 68, 68, if mic_resp.hovered() { 44 } else { 30 }),
                            Color32::from_rgba_unmultiplied(248, 113, 113, 105),
                            Color32::from_rgb(248, 113, 113),
                            Color32::from_rgb(254, 202, 202),
                        )
                    };
                    let mic_pill_r = if medal { 7.0 } else { 8.0 };
                    ui.painter().rect_filled(mic_rect, Rounding::same(mic_pill_r), mic_bg);
                    ui.painter().rect_stroke(
                        mic_rect,
                        Rounding::same(mic_pill_r),
                        Stroke::new(1.0_f32, mic_border),
                    );
                    let mic_ic_rect = Rect::from_center_size(
                        Pos2::new(mic_rect.left() + 14.0, mic_rect.center().y),
                        Vec2::splat(13.0),
                    );
                    paint_icon(ui.painter(), mic_ic_rect, UiIcon::Mic, mic_ic_col);
                    if !mic_on {
                        ui.painter().line_segment(
                            [
                                Pos2::new(mic_ic_rect.left() + 1.5, mic_ic_rect.bottom() - 1.5),
                                Pos2::new(mic_ic_rect.right() - 1.5, mic_ic_rect.top() + 1.5),
                            ],
                            Stroke::new(1.4_f32, mic_ic_col),
                        );
                    }
                    ui.painter().text(
                        Pos2::new(mic_rect.left() + 25.0, mic_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        mic_text,
                        if medal { FontId::proportional(12.0) } else { ui_semibold(12.0) },
                        mic_fg,
                    );
                    let mic_tip = tr_ui(if mic_on {
                        "Microphone recording enabled globally (click to mute)"
                    } else {
                        "Microphone recording muted globally (click to unmute)"
                    });
                    if mic_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(mic_tip)
                        .clicked()
                    {
                        state.snapshot.config.mic_enabled = !mic_on;
                        state.dispatch_ipc(IpcRequest::SetMicEnabled(!mic_on), now_secs);
                    }

                    let search_t = ui.ctx().animate_bool_with_time(
                        Id::new("search_expand_t"),
                        state.search_open,
                        0.18,
                    );
                    let search_eased = 1.0 - (1.0 - search_t).powi(3);
                    if state.search_open || search_t > 0.01 {
                        let box_w = 28.0 + (168.0 - 28.0) * search_eased;
                        let (s_rect, _) = ui.allocate_exact_size(Vec2::new(box_w, 28.0), Sense::hover());
                        let search_hot = ui.rect_contains_pointer(s_rect)
                            || ui.memory(|m| m.has_focus(Id::new("search_box")));
                        let search_fill = if medal {
                            if search_hot { card_bg() } else { pill_bg() }
                        } else if search_hot {
                            Color32::from_rgba_unmultiplied(24, 24, 27, (245.0 * search_t) as u8)
                        } else {
                            Color32::from_rgba_unmultiplied(24, 24, 27, (230.0 * search_t) as u8)
                        };
                        ui.painter().rect_filled(s_rect, Rounding::same(7.0), search_fill);
                        let stroke_col = if search_hot { border_bright() } else { border_col() };
                        ui.painter().rect_stroke(
                            s_rect,
                            Rounding::same(7.0),
                            Stroke::new(1.0_f32, stroke_col.gamma_multiply(search_t)),
                        );
                        paint_icon(
                            ui.painter(),
                            Rect::from_center_size(
                                Pos2::new(s_rect.left() + 14.0, s_rect.center().y),
                                Vec2::splat(13.0),
                            ),
                            UiIcon::Search,
                            lerp_color(text_muted(), accent.color(), search_t),
                        );
                        if state.search_open && search_t > 0.55 {
                            let edit_rect = Rect::from_min_max(
                                Pos2::new(s_rect.left() + 26.0, s_rect.top() + 3.0),
                                Pos2::new(s_rect.right() - 24.0, s_rect.bottom() - 3.0),
                            );
                            ui.put(
                                edit_rect,
                                TextEdit::singleline(&mut state.search_query)
                                    .id(Id::new("search_box"))
                                    .frame(false)
                                    .hint_text(tr_ui("Search clips or games..."))
                                    .text_color(text_primary())
                                    .font(FontId::proportional(12.0)),
                            );
                            let close_r = Rect::from_center_size(
                                Pos2::new(s_rect.right() - 13.0, s_rect.center().y),
                                Vec2::splat(18.0),
                            );
                            let close_resp = ui.interact(close_r, Id::new("search_clear"), Sense::click());
                            paint_icon(
                                ui.painter(),
                                close_r.shrink(4.0),
                                UiIcon::Close,
                                if close_resp.hovered() { text_primary() } else { text_muted() },
                            );
                            if close_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                state.search_query.clear();
                                state.search_open = false;
                            }
                        }
                    } else {
                        let (s_rect, s_resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                        s_resp.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                true,
                                tr_ui("Search clips or games..."),
                            )
                        });
                        if s_resp.hovered() {
                            ui.painter().rect_filled(s_rect, Rounding::same(6.0), pill_bg());
                        }
                        paint_icon(
                            ui.painter(),
                            s_rect.shrink(7.0),
                            UiIcon::Search,
                            if s_resp.hovered() { text_primary() } else { text_muted() },
                        );
                        if s_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            state.search_open = true;
                        }
                    }
                });
            });
        });
}

fn hotkey_keycaps(combo: &str) -> Vec<String> {
    combo
        .split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"))
        .map(|part| {
            rewind::win_ffi::hotkey_display_label(part)
                .trim()
                .to_ascii_uppercase()
        })
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("NONE"))
        .collect()
}

fn medal_keycap_width(painter: &egui::Painter, label: &str) -> f32 {
    let tw = painter
        .layout_no_wrap(label.to_owned(), medal_semibold(11.0), MEDAL_PRIMARY)
        .size()
        .x;
    (tw + 14.0).max(24.0)
}

fn medal_keycaps_width(painter: &egui::Painter, labels: &[String]) -> f32 {
    if labels.is_empty() {
        return 0.0;
    }
    labels
        .iter()
        .map(|l| medal_keycap_width(painter, l))
        .sum::<f32>()
        + 4.0 * (labels.len() - 1) as f32
}

fn paint_medal_keycaps(
    painter: &egui::Painter,
    labels: &[String],
    x: f32,
    cy: f32,
    border: Color32,
) -> f32 {
    let mut cx = x;
    for (i, label) in labels.iter().enumerate() {
        let w = medal_keycap_width(painter, label);
        let r = Rect::from_min_size(Pos2::new(cx, cy - 10.0), Vec2::new(w, 20.0));
        painter.rect_filled(r, Rounding::same(4.0), MEDAL_KEYCAP_BG);
        painter.rect_stroke(
            r,
            Rounding::same(4.0),
            Stroke::new(1.0_f32, border),
        );
        painter.text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            label,
            medal_semibold(11.0),
            MEDAL_PRIMARY,
        );
        cx += w;
        if i + 1 < labels.len() {
            cx += 4.0;
        }
    }
    cx - x
}

fn medal_arrow_button(ui: &mut Ui, icon: UiIcon, enabled: bool) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(22.0), sense);
    let color = if !enabled {
        MEDAL_ARROW
    } else if resp.hovered() {
        MEDAL_PRIMARY
    } else {
        MEDAL_TOP_SECONDARY
    };
    paint_icon_stroke(ui.painter(), rect.shrink(5.0), icon, color, 1.6);
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

fn render_top_bar_medal(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    pop: &mut PopoverLayout,
    now_secs: f64,
    modal_blocking: bool,
) {
    let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    egui::TopBottomPanel::top("top_command_bar")
        .exact_height(44.0)
        .frame(
            egui::Frame::none()
                .fill(MEDAL_BAR_BG)
                .stroke(Stroke::NONE),
        )
        .show(ctx, |ui| {
            let full = ui.max_rect();
            ui.allocate_ui_with_layout(
                Vec2::new(full.width(), full.height()),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    ui.add_space(14.0);

                    let rewind_text_w = ui
                        .painter()
                        .layout_no_wrap(
                            "Rewind".to_owned(),
                            medal_semibold(13.5),
                            MEDAL_PRIMARY,
                        )
                        .size()
                        .x;
                    let (logo_group, logo_resp) = ui.allocate_exact_size(
                        Vec2::new(20.0 + 7.0 + rewind_text_w, 28.0),
                        Sense::click(),
                    );
                    let logo_r = Rect::from_center_size(
                        Pos2::new(logo_group.left() + 10.0, logo_group.center().y),
                        Vec2::splat(20.0),
                    );
                    if let Some(tex) = &state.app_icon_texture {
                        ui.painter().image(
                            tex.id(),
                            logo_r,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    } else {
                        paint_icon(
                            ui.painter(),
                            logo_r.shrink(2.0),
                            UiIcon::Library,
                            MEDAL_PRIMARY,
                        );
                    }
                    ui.painter().text(
                        Pos2::new(logo_r.right() + 7.0, logo_group.center().y),
                        egui::Align2::LEFT_CENTER,
                        "Rewind",
                        medal_semibold(13.5),
                        MEDAL_PRIMARY,
                    );
                    if logo_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                        && !modal_blocking
                    {
                        if state.selected_clip_id.is_some() {
                            state.close_clip_modal();
                        }
                        state.navigate(NavTab::Home);
                    }

                    let can_back = state.selected_clip_id.is_some() || state.can_go_back();
                    let back_resp = medal_arrow_button(ui, UiIcon::ChevronLeft, can_back);
                    if back_resp.clicked() && !modal_blocking {
                        if state.selected_clip_id.is_some() {
                            state.close_clip_modal();
                        } else {
                            state.go_back();
                        }
                    }
                    let fwd_resp =
                        medal_arrow_button(ui, UiIcon::ChevronRight, state.can_go_forward());
                    if fwd_resp.clicked() && !modal_blocking {
                        if state.selected_clip_id.is_some() {
                            state.close_clip_modal();
                        }
                        state.go_forward();
                    }

                    let source_text: String = if state.restarting_from_pid.is_some() {
                        tr_ui("Restarting Daemon...").to_owned()
                    } else if let Some(game) = &state.snapshot.active_game {
                        game.clone()
                    } else if let Some(manual) = &state.snapshot.manual_source {
                        if manual.eq_ignore_ascii_case("Desktop") {
                            tr_ui("Desktop").to_owned()
                        } else {
                            manual.clone()
                        }
                    } else {
                        tr_ui("Waiting For Game").to_owned()
                    };
                    let source_display = truncate_text(&source_text, 28);
                    let src_is_desktop = state.snapshot.active_game.is_none()
                        && state
                            .snapshot
                            .manual_source
                            .as_deref()
                            .is_some_and(|m| m.eq_ignore_ascii_case("Desktop"));
                    let src_icon = if src_is_desktop {
                        UiIcon::Monitor
                    } else {
                        UiIcon::Gamepad
                    };
                    let src_icon_sz = if src_is_desktop { 15.0 } else { 18.0 };
                    let source_font = medal_semibold(13.0);
                    let source_tw = ui
                        .painter()
                        .layout_no_wrap(
                            source_display.clone(),
                            source_font.clone(),
                            MEDAL_TOP_SECONDARY,
                        )
                        .size()
                        .x;
                    let (src_rect, _src_raw) = ui.allocate_exact_size(
                        Vec2::new(src_icon_sz + 7.0 + source_tw + 2.0, 28.0),
                        Sense::hover(),
                    );
                    let src_resp =
                        ui.interact(src_rect, Id::new("medal_top_src"), Sense::click());
                    let src_hot = src_resp.hovered()
                        || state.active_popup == ActivePopup::CaptureSource;
                    let src_col = if src_hot {
                        MEDAL_PRIMARY
                    } else {
                        MEDAL_TOP_SECONDARY
                    };
                    paint_icon_stroke(
                        ui.painter(),
                        Rect::from_center_size(
                            Pos2::new(src_rect.left() + src_icon_sz * 0.5, src_rect.center().y),
                            Vec2::splat(src_icon_sz),
                        ),
                        src_icon,
                        if src_hot {
                            MEDAL_PRIMARY
                        } else {
                            MEDAL_TOP_SECONDARY
                        },
                        1.6,
                    );
                    ui.painter().text(
                        Pos2::new(src_rect.left() + src_icon_sz + 7.0, src_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        &source_display,
                        source_font,
                        src_col,
                    );
                    if src_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                        && !modal_blocking
                    {
                        state.toggle_popup(ActivePopup::CaptureSource);
                        pop.toggled_this_frame = true;
                    }
                    if state.active_popup == ActivePopup::CaptureSource {
                        pop.anchor = Some(src_rect);
                    }

                    ui.add_space(6.0);

                    let clip_labels =
                        hotkey_keycaps(&state.snapshot.config.hotkey_save_clip);
                    let clip_kc_w = medal_keycaps_width(ui.painter(), &clip_labels);
                    let clip_text = state.snapshot.config.clip_length.short_label();
                    let clip_font = medal_semibold(13.0);
                    let clip_tw = ui
                        .painter()
                        .layout_no_wrap(
                            clip_text.to_owned(),
                            clip_font.clone(),
                            MEDAL_PRIMARY,
                        )
                        .size()
                        .x;
                    let clip_gap = if clip_labels.is_empty() { 0.0 } else { 7.0 };
                    let clip_total = clip_kc_w + clip_gap + clip_tw + 17.0;
                    let (clip_rect, _) = ui.allocate_exact_size(
                        Vec2::new(clip_total, 28.0),
                        Sense::hover(),
                    );
                    let clip_key_r = Rect::from_min_max(
                        clip_rect.left_top(),
                        Pos2::new(clip_rect.left() + clip_kc_w.max(1.0), clip_rect.bottom()),
                    );
                    let clip_drop_r = Rect::from_min_max(
                        Pos2::new(clip_rect.left() + clip_kc_w + clip_gap, clip_rect.top()),
                        clip_rect.right_bottom(),
                    );
                    let key_resp = ui.interact(
                        clip_key_r,
                        Id::new("medal_clip_key_btn"),
                        if clip_labels.is_empty() { Sense::hover() } else { Sense::click() },
                    );
                    let label_resp = ui.interact(
                        clip_drop_r,
                        Id::new("medal_clip_len_btn"),
                        Sense::click(),
                    );
                    let clip_open = state.active_popup == ActivePopup::ClipLength;
                    if !clip_labels.is_empty() {
                        paint_medal_keycaps(
                            ui.painter(),
                            &clip_labels,
                            clip_rect.left(),
                            clip_rect.center().y,
                            if key_resp.hovered() || clip_open {
                                Color32::from_rgb(0x43, 0x43, 0x44)
                            } else {
                                MEDAL_KEYCAP_BORDER
                            },
                        );
                    }
                    let clip_text_x = clip_rect.left() + clip_kc_w + clip_gap;
                    ui.painter().text(
                        Pos2::new(clip_text_x, clip_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        clip_text,
                        clip_font,
                        if label_resp.hovered() || clip_open {
                            Color32::WHITE
                        } else {
                            MEDAL_TOP_SECONDARY
                        },
                    );
                    paint_icon_stroke(
                        ui.painter(),
                        Rect::from_center_size(
                            Pos2::new(clip_rect.right() - 6.0, clip_rect.center().y + 0.5),
                            Vec2::splat(11.0),
                        ),
                        UiIcon::ChevronDown,
                        if label_resp.hovered() || clip_open {
                            MEDAL_PRIMARY
                        } else {
                            MEDAL_TOP_SECONDARY
                        },
                        1.4,
                    );
                    if !modal_blocking
                        && key_resp
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                    {
                        state.dispatch_ipc(IpcRequest::SaveClipNow, now_secs);
                    }
                    if !modal_blocking
                        && label_resp
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                    {
                        state.toggle_popup(ActivePopup::ClipLength);
                        pop.toggled_this_frame = true;
                    }
                    if state.active_popup == ActivePopup::ClipLength {
                        pop.anchor = Some(clip_rect);
                    }

                    ui.add_space(6.0);

                    let mut rec_labels =
                        hotkey_keycaps(&state.snapshot.config.hotkey_toggle_recording);
                    if rec_labels.is_empty() {
                        rec_labels = hotkey_keycaps("F10");
                    }
                    let rec_kc_w = medal_keycaps_width(ui.painter(), &rec_labels);
                    let rec_text = tr_ui("Long Recording");
                    let rec_font = medal_semibold(13.0);
                    let rec_tw = ui
                        .painter()
                        .layout_no_wrap(
                            rec_text.to_owned(),
                            rec_font.clone(),
                            MEDAL_TOP_SECONDARY,
                        )
                        .size()
                        .x;
                    let rec_active =
                        state.restarting_from_pid.is_none() && state.snapshot.recording_active;
                    let rec_gap = if rec_labels.is_empty() { 0.0 } else { 7.0 };
                    let rec_dot_w = if rec_active { 10.0 } else { 0.0 };
                    let rec_total = rec_kc_w + rec_gap + rec_dot_w + rec_tw + 4.0;
                    let (rec_rect, _rec_raw) = ui.allocate_exact_size(
                        Vec2::new(rec_total, 28.0),
                        Sense::hover(),
                    );
                    let rec_resp =
                        ui.interact(rec_rect, Id::new("medal_top_record_btn"), Sense::click());
                    let rec_hot = rec_resp.hovered();
                    if !rec_labels.is_empty() {
                        paint_medal_keycaps(
                            ui.painter(),
                            &rec_labels,
                            rec_rect.left(),
                            rec_rect.center().y,
                            if rec_active {
                                Color32::from_rgb(104, 56, 62)
                            } else if rec_hot {
                                Color32::from_rgb(0x43, 0x43, 0x44)
                            } else {
                                MEDAL_KEYCAP_BORDER
                            },
                        );
                    }
                    let mut rec_x = rec_rect.left() + rec_kc_w + rec_gap;
                    if rec_active {
                        ui.painter().circle_filled(
                            Pos2::new(rec_x + 4.0, rec_rect.center().y),
                            3.0,
                            Color32::from_rgb(248, 113, 113),
                        );
                        rec_x += rec_dot_w;
                    }
                    ui.painter().text(
                        Pos2::new(rec_x, rec_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        rec_text,
                        rec_font,
                        if rec_active {
                            Color32::from_rgb(248, 113, 113)
                        } else if rec_hot {
                            MEDAL_PRIMARY
                        } else {
                            MEDAL_TOP_SECONDARY
                        },
                    );
                    let rec_tip = tr_ui(if rec_active {
                        "Stop manual recording and save to library"
                    } else {
                        "Start manual recording (game or screen)"
                    });
                    if !modal_blocking
                        && rec_resp
                            .on_hover_text(rec_tip)
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                    {
                        state.dispatch_ipc(IpcRequest::ToggleRecording, now_secs);
                    }

                    ui.add_space(2.0);
                    let replay_on =
                        state.restarting_from_pid.is_none() && state.snapshot.replay_on;
                    let replay_text = tr_ui(if replay_on {
                        "Replay On"
                    } else {
                        "Replay Off"
                    });
                    let replay_font = medal_semibold(12.0);
                    let replay_tw = ui
                        .painter()
                        .layout_no_wrap(
                            replay_text.to_owned(),
                            replay_font.clone(),
                            MEDAL_PRIMARY,
                        )
                        .size()
                        .x;
                    let (r_rect, r_resp) = ui.allocate_exact_size(
                        Vec2::new((replay_tw + 40.0).max(88.0), 28.0),
                        Sense::click(),
                    );
                    r_resp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, replay_text)
                    });
                    let (r_bg, r_border, r_dot, r_fg) = if replay_on {
                        (
                            Color32::from_rgb(0x16, 0x3A, 0x30),
                            Color32::from_rgb(0x22, 0x5C, 0x49),
                            Color32::from_rgb(0x34, 0xD3, 0x9B),
                            Color32::from_rgb(0xC6, 0xF3, 0xE3),
                        )
                    } else {
                        (
                            if r_resp.hovered() {
                                Color32::from_rgb(0x28, 0x28, 0x2A)
                            } else {
                                Color32::from_rgb(0x1F, 0x1F, 0x20)
                            },
                            Color32::from_rgb(0x3B, 0x3B, 0x3C),
                            Color32::from_rgb(0x70, 0x74, 0x80),
                            MEDAL_TOP_SECONDARY,
                        )
                    };
                    ui.painter().rect_filled(r_rect, Rounding::same(7.0), r_bg);
                    ui.painter().rect_stroke(
                        r_rect,
                        Rounding::same(7.0),
                        Stroke::new(1.0_f32, r_border),
                    );
                    ui.painter().circle_filled(
                        Pos2::new(r_rect.left() + 14.0, r_rect.center().y),
                        3.5,
                        r_dot,
                    );
                    ui.painter().text(
                        Pos2::new(r_rect.left() + 25.0, r_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        replay_text,
                        replay_font,
                        r_fg,
                    );
                    if r_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(tr_ui(if replay_on {
                            "Replay buffer is on (click to turn off)"
                        } else {
                            "Replay buffer is off (click to turn on)"
                        }))
                        .clicked()
                    {
                        state.dispatch_ipc(IpcRequest::SetReplay(!replay_on), now_secs);
                    }

                    let mic_on = state.snapshot.config.mic_enabled;
                    let mic_text = tr_ui(if mic_on { "Mic On" } else { "Mic Muted" });
                    let mic_font = medal_semibold(12.0);
                    let mic_tw = ui
                        .painter()
                        .layout_no_wrap(mic_text.to_owned(), mic_font.clone(), MEDAL_PRIMARY)
                        .size()
                        .x;
                    let (mic_rect, mic_resp) = ui.allocate_exact_size(
                        Vec2::new((mic_tw + 42.0).max(86.0), 28.0),
                        Sense::click(),
                    );
                    mic_resp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, mic_text)
                    });
                    let (mic_bg, mic_border, mic_ic, mic_fg) = if mic_on {
                        (
                            if mic_resp.hovered() {
                                Color32::from_rgb(0x28, 0x28, 0x2A)
                            } else {
                                Color32::from_rgb(0x1F, 0x1F, 0x20)
                            },
                            Color32::from_rgb(0x3B, 0x3B, 0x3C),
                            Color32::from_rgb(0x34, 0xD3, 0x9B),
                            MEDAL_PRIMARY,
                        )
                    } else {
                        (
                            Color32::from_rgba_unmultiplied(0xEF, 0x44, 0x44, 26),
                            Color32::from_rgb(0x6B, 0x2E, 0x33),
                            Color32::from_rgb(0xF8, 0x71, 0x71),
                            Color32::from_rgb(0xB3, 0xB1, 0xB6),
                        )
                    };
                    ui.painter().rect_filled(mic_rect, Rounding::same(7.0), mic_bg);
                    ui.painter().rect_stroke(
                        mic_rect,
                        Rounding::same(7.0),
                        Stroke::new(1.0_f32, mic_border),
                    );
                    let mic_ic_rect = Rect::from_center_size(
                        Pos2::new(mic_rect.left() + 16.0, mic_rect.center().y),
                        Vec2::splat(13.0),
                    );
                    paint_icon(ui.painter(), mic_ic_rect, UiIcon::Mic, mic_ic);
                    if !mic_on {
                        ui.painter().line_segment(
                            [
                                Pos2::new(mic_ic_rect.left() + 1.5, mic_ic_rect.bottom() - 1.5),
                                Pos2::new(mic_ic_rect.right() - 1.5, mic_ic_rect.top() + 1.5),
                            ],
                            Stroke::new(1.4_f32, mic_ic),
                        );
                    }
                    ui.painter().text(
                        Pos2::new(mic_rect.left() + 28.0, mic_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        mic_text,
                        mic_font,
                        mic_fg,
                    );
                    let mic_tip = tr_ui(if mic_on {
                        "Microphone recording enabled globally (click to mute)"
                    } else {
                        "Microphone recording muted globally (click to unmute)"
                    });
                    if mic_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(mic_tip)
                        .clicked()
                    {
                        state.snapshot.config.mic_enabled = !mic_on;
                        state.dispatch_ipc(IpcRequest::SetMicEnabled(!mic_on), now_secs);
                    }

                    let search_open = state.search_open;
                    let right_w = if search_open { 404.0 } else { 224.0 };
                    let drag_w = (ui.available_width() - right_w).max(0.0);
                    if drag_w > 1.0 {
                        let (_, drag_resp) = ui.allocate_exact_size(
                            Vec2::new(drag_w, 36.0),
                            Sense::click_and_drag(),
                        );
                        if drag_resp.drag_started_by(egui::PointerButton::Primary) {
                            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                        }
                        if drag_resp.double_clicked() {
                            ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_maximized));
                        }
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let close_resp = window_ctrl_button(ui, UiIcon::Close, true);
                        if close_resp.clicked() {
                            if state.daemon_connected
                                && (state.snapshot.replay_on || state.snapshot.recording_active)
                                && !state.snapshot.config.suppress_recording_close_prompt
                            {
                                state.show_close_recording_notice = true;
                            } else {
                                state.allow_close_now = true;
                                ctx.send_viewport_cmd(ViewportCommand::Close);
                            }
                        }
                        let max_resp = window_ctrl_button(ui, UiIcon::Maximize, false);
                        if max_resp.clicked() {
                            ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_maximized));
                        }
                        let min_resp = window_ctrl_button(ui, UiIcon::Minimize, false);
                        if min_resp.clicked() {
                            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                        }
                        let (sep_r, _) =
                            ui.allocate_exact_size(Vec2::new(8.0, 20.0), Sense::hover());
                        ui.painter().line_segment(
                            [
                                Pos2::new(sep_r.center().x, sep_r.top() + 1.0),
                                Pos2::new(sep_r.center().x, sep_r.bottom() - 1.0),
                            ],
                            Stroke::new(1.0_f32, Color32::from_rgb(0x3B, 0x3B, 0x3C)),
                        );

                        let av_resp = avatar_button(
                            ui,
                            state.profile_avatar_texture.as_ref(),
                            state.active_popup == ActivePopup::Profile,
                            accent,
                        );
                        if av_resp.clicked() {
                            state.toggle_popup(ActivePopup::Profile);
                            pop.toggled_this_frame = true;
                        }
                        if state.active_popup == ActivePopup::Profile {
                            pop.anchor = Some(av_resp.rect);
                        }

                        let bell_active = state.active_popup == ActivePopup::Notifications;
                        let (bell_rect, bell_resp) =
                            ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                        if bell_active || bell_resp.hovered() {
                            ui.painter().rect_filled(
                                bell_rect,
                                Rounding::same(6.0),
                                nav_hover_bg(),
                            );
                        }
                        paint_icon_stroke(
                            ui.painter(),
                            bell_rect.shrink(6.5),
                            UiIcon::Bell,
                            if bell_active || bell_resp.hovered() {
                                MEDAL_PRIMARY
                            } else {
                                MEDAL_MUTED
                            },
                            1.6,
                        );
                        if bell_resp
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            state.toggle_popup(ActivePopup::Notifications);
                            pop.toggled_this_frame = true;
                        }
                        if bell_active {
                            pop.anchor = Some(bell_rect);
                        }

                        let search_t = ui.ctx().animate_bool_with_time(
                            Id::new("medal_search_expand_t"),
                            state.search_open,
                            0.18,
                        );
                        let search_eased = 1.0 - (1.0 - search_t).powi(3);
                        if state.search_open || search_t > 0.01 {
                            let box_w = 28.0 + (168.0 - 28.0) * search_eased;
                            let (s_rect, _) = ui.allocate_exact_size(
                                Vec2::new(box_w, 28.0),
                                Sense::hover(),
                            );
                            let search_hot = ui.rect_contains_pointer(s_rect)
                                || ui.memory(|m| m.has_focus(Id::new("search_box")));
                            let fill = if search_hot {
                                Color32::from_rgb(0x28, 0x28, 0x29)
                            } else {
                                Color32::from_rgb(0x1F, 0x1F, 0x20)
                            };
                            ui.painter().rect_filled(
                                s_rect,
                                Rounding::same(6.0),
                                fill.gamma_multiply(search_t),
                            );
                            let stroke_col = if search_hot {
                                MEDAL_KEYCAP_BORDER
                            } else {
                                MEDAL_SEG_BORDER
                            };
                            ui.painter().rect_stroke(
                                s_rect,
                                Rounding::same(6.0),
                                Stroke::new(1.0_f32, stroke_col.gamma_multiply(search_t)),
                            );
                            paint_icon_stroke(
                                ui.painter(),
                                Rect::from_center_size(
                                    Pos2::new(s_rect.left() + 14.0, s_rect.center().y),
                                    Vec2::splat(13.0),
                                ),
                                UiIcon::Search,
                                if search_hot { MEDAL_PRIMARY } else { MEDAL_TOP_SECONDARY },
                                1.6,
                            );
                            if state.search_open && search_t > 0.55 {
                                let edit_rect = Rect::from_min_max(
                                    Pos2::new(s_rect.left() + 26.0, s_rect.top() + 3.0),
                                    Pos2::new(s_rect.right() - 24.0, s_rect.bottom() - 3.0),
                                );
                                ui.put(
                                    edit_rect,
                                    TextEdit::singleline(&mut state.search_query)
                                        .id(Id::new("search_box"))
                                        .frame(false)
                                        .hint_text(tr_ui("Search clips or games..."))
                                        .text_color(MEDAL_PRIMARY)
                                        .font(FontId::proportional(12.0)),
                                );
                                let close_r = Rect::from_center_size(
                                    Pos2::new(s_rect.right() - 13.0, s_rect.center().y),
                                    Vec2::splat(18.0),
                                );
                                let close_resp =
                                    ui.interact(close_r, Id::new("search_clear"), Sense::click());
                                paint_icon(
                                    ui.painter(),
                                    close_r.shrink(4.0),
                                    UiIcon::Close,
                                    if close_resp.hovered() {
                                        MEDAL_PRIMARY
                                    } else {
                                        MEDAL_MUTED
                                    },
                                );
                                if close_resp
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    state.search_query.clear();
                                    state.search_open = false;
                                }
                            }
                        } else {
                            let (s_rect, s_resp) =
                                ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                            if s_resp.hovered() {
                                ui.painter().rect_filled(
                                    s_rect,
                                    Rounding::same(6.0),
                                    nav_hover_bg(),
                                );
                            }
                            paint_icon_stroke(
                                ui.painter(),
                                s_rect.shrink(7.0),
                                UiIcon::Search,
                                if s_resp.hovered() {
                                    MEDAL_PRIMARY
                                } else {
                                    MEDAL_TOP_SECONDARY
                                },
                                1.6,
                            );
                            if s_resp
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                state.search_open = true;
                            }
                        }
                        ui.add_space(6.0);
                    });
                },
            );
        });
}

fn medal_storage_entries(state: &RewindUiState) -> (String, String, f32) {
    let used_gb = state.used_storage_gb();
    let used_lbl = format!("{used_gb:.1} GB");
    let quota_gb = state.snapshot.config.max_storage_gb;
    if quota_gb > 0 {
        let max_lbl = format!("{quota_gb} GB");
        let ratio = (used_gb / quota_gb as f32).clamp(0.0, 1.0);
        return (used_lbl, max_lbl, ratio);
    }
    let folder = state.snapshot.config.clips_folder.trim();
    let path = if folder.is_empty() {
        std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."))
    } else {
        std::path::PathBuf::from(folder)
    };
    if let Some(total_bytes) = rewind::library::total_disk_space_bytes(&path) {
        let total_gb = total_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
        let max_lbl = if total_gb >= 1024.0 {
            format!("{:.1} TB", total_gb / 1024.0)
        } else {
            format!("{total_gb:.0} GB")
        };
        let ratio = if total_bytes > 0 {
            (state.snapshot.used_storage_bytes as f64 / total_bytes as f64).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        (used_lbl, max_lbl, ratio)
    } else {
        (used_lbl, "Disk".to_owned(), 0.0)
    }
}

fn render_sidebar_medal(ctx: &egui::Context, state: &mut RewindUiState) {
    let lang = state.snapshot.config.language;
    egui::SidePanel::left("nav_sidebar")
        .exact_width(56.0)
        .resizable(false)
        .frame(
            egui::Frame::none()
                .fill(MEDAL_BAR_BG)
                .stroke(Stroke::NONE),
        )
        .show(ctx, |ui| {
            let blocked = state.edit_discard_prompt_open
                || state.trim_replace_confirm.is_some()
                || state.rename_modal_clip.is_some()
                || state.show_close_recording_notice
                || state.show_import_modal
                || !state.snapshot.config.onboarding_completed
                || state.force_onboarding_preview
                || state.tour_step.is_some();
            if blocked {
                ui.disable();
            }
            let modal_has_unsaved = state.selected_clip_id.is_some_and(|cid| {
                let dur = state
                    .snapshot
                    .clips
                    .iter()
                    .find(|c| c.id == cid)
                    .map(|c| c.duration_secs.max(0.5))
                    .unwrap_or(0.5);
                state.trim_start_secs > 0.05
                    || (dur - state.trim_end_secs) > 0.05
                    || !state.edit_muted_tracks.is_empty()
                    || !state.edit_cut_ranges.is_empty()
                    || !state.edit_audio_mute_ranges.is_empty()
                    || !state.edit_track_volumes.is_empty()
                    || state.edit_solo_track.is_some()
                    || !state.edit_split_points.is_empty()
                    || !state.edit_audio_split_points.is_empty()
            });
            let medal_rail_go = |state: &mut RewindUiState, tab: NavTab, cat: Option<SettingsCategory>| {
                if state.selected_clip_id.is_some() {
                    if modal_has_unsaved {
                        state.edit_discard_prompt_open = true;
                        return;
                    }
                    state.close_clip_modal();
                }
                if let Some(c) = cat {
                    state.settings_category = c;
                }
                state.navigate(tab);
            };
            let full = ui.max_rect();
            ui.allocate_ui_with_layout(
                Vec2::new(full.width(), full.height()),
                Layout::top_down(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    ui.add_space(11.0);
                    let items = [
                        (NavTab::Home, UiIcon::Home, rewind::i18n::tr(lang, "Home")),
                        (
                            NavTab::AllClips,
                            UiIcon::Library,
                            rewind::i18n::tr(lang, "All Clips"),
                        ),
                        (
                            NavTab::Favorites,
                            UiIcon::StarOutline,
                            rewind::i18n::tr(lang, "Favorites"),
                        ),
                        (
                            NavTab::Folders,
                            UiIcon::Folder,
                            rewind::i18n::tr(lang, "Folders"),
                        ),
                    ];
                    let active_idx = items
                        .iter()
                        .position(|(tab, _, _)| *tab == state.active_tab);
                    let pill_y = if let Some(idx) = active_idx {
                        let target = full.top() + 11.0 + idx as f32 * 46.0 + 18.0;
                        ui.ctx()
                            .animate_value_with_time(Id::new("medal_rail_pill_y"), target, 0.2)
                    } else {
                        full.top() - 100.0
                    };
                    for (idx, (tab, icon, tip)) in items.iter().copied().enumerate() {
                        let active = state.active_tab == tab;
                        let (rect, resp) =
                            ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
                        resp.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tip)
                        });
                        let hov_t = ui.ctx().animate_bool_with_time(
                            Id::new(("medal_rail_hov", idx)),
                            resp.hovered() && !active,
                            0.12,
                        );
                        if active {
                            let pill = Rect::from_center_size(
                                Pos2::new(rect.center().x, pill_y),
                                Vec2::splat(36.0),
                            );
                            ui.painter().rect_filled(
                                pill,
                                Rounding::same(10.0),
                                MEDAL_SEG_ACTIVE,
                            );
                        } else if hov_t > 0.01 {
                            ui.painter().rect_filled(
                                rect,
                                Rounding::same(10.0),
                                Color32::from_rgba_unmultiplied(
                                    255,
                                    255,
                                    255,
                                    (18.0 * hov_t) as u8,
                                ),
                            );
                        }
                        let col = if active {
                            Color32::WHITE
                        } else if resp.hovered() {
                            MEDAL_PRIMARY
                        } else {
                            MEDAL_RAIL_INACTIVE
                        };
                        paint_icon_stroke(
                            ui.painter(),
                            rect.shrink(9.0),
                            icon,
                            col,
                            if active { 2.0 } else { 1.7 },
                        );
                        if resp
                            .on_hover_text(tip)
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            medal_rail_go(state, tab, None);
                        }
                    }

                    let is_unlimited = state.snapshot.config.max_storage_gb == 0;
                    let ring_vis = ui.ctx().animate_bool_with_time(
                        Id::new("medal_rail_storage_vis"),
                        !is_unlimited,
                        0.22,
                    );
                    let ring_block_h = (58.0 + 6.0) * ring_vis;
                    let bottom_reserve = 4.0 + ring_block_h + 36.0 + 18.0;
                    let avail = ui.available_height();
                    if avail > bottom_reserve {
                        ui.add_space(avail - bottom_reserve);
                    }
                    if ring_vis > 0.01 {
                    let ring_h = 58.0 * ring_vis;
                    let (ring_rect, ring_resp) =
                        ui.allocate_exact_size(Vec2::new(44.0, ring_h), Sense::click());
                    let ring_painter = ui.painter().with_clip_rect(ring_rect);
                    let (used_lbl, max_lbl, ratio) = medal_storage_entries(state);
                    let ring_center = Pos2::new(ring_rect.center().x, ring_rect.top() + 14.0);
                    let ring_r = 11.0_f32;
                    ring_painter.circle_stroke(
                        ring_center,
                        ring_r,
                        Stroke::new(2.5_f32, track_bg()),
                    );
                    if ratio > 0.005 {
                        let segs = 28usize;
                        let max_i = ((segs as f32) * ratio).ceil() as usize;
                        let mut arc_pts = Vec::with_capacity(max_i + 1);
                        for i in 0..=max_i {
                            let frac = (i as f32 / segs as f32).min(ratio);
                            let ang = -FRAC_PI_2 + frac * TAU;
                            arc_pts.push(Pos2::new(
                                ring_center.x + ang.cos() * ring_r,
                                ring_center.y + ang.sin() * ring_r,
                            ));
                        }
                        if arc_pts.len() >= 2 {
                            ring_painter.add(Shape::line(
                                arc_pts,
                                Stroke::new(2.5_f32, MEDAL_PRIMARY),
                            ));
                        }
                    }
                    ring_painter.text(
                        Pos2::new(ring_rect.center().x, ring_rect.top() + 35.0),
                        egui::Align2::CENTER_CENTER,
                        &used_lbl,
                        medal_semibold(11.0),
                        MEDAL_PRIMARY,
                    );
                    ring_painter.text(
                        Pos2::new(ring_rect.center().x, ring_rect.top() + 48.0),
                        egui::Align2::CENTER_CENTER,
                        &max_lbl,
                        FontId::proportional(9.5),
                        MEDAL_MUTED,
                    );
                    let storage_tip =
                        format!("{used_lbl} / {max_lbl} — {}", tr_ui("Open Storage Settings"));
                    ring_resp.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Button,
                            true,
                            &storage_tip,
                        )
                    });
                    if ring_resp
                        .on_hover_text(storage_tip)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        medal_rail_go(state, NavTab::Settings, Some(SettingsCategory::Storage));
                    }
                    ui.add_space(6.0);
                    }
                    let is_set = state.active_tab == NavTab::Settings;
                    let (set_rect, set_resp) =
                        ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
                    if is_set {
                        ui.painter().rect_filled(
                            set_rect,
                            Rounding::same(10.0),
                            MEDAL_SEG_ACTIVE,
                        );
                    }
                    paint_icon_stroke(
                        ui.painter(),
                        set_rect.shrink(9.0),
                        UiIcon::Gear,
                        if is_set {
                            Color32::WHITE
                        } else if set_resp.hovered() {
                            MEDAL_PRIMARY
                        } else {
                            MEDAL_RAIL_INACTIVE
                        },
                        1.8,
                    );
                    if set_resp
                        .on_hover_text(tr_ui("Settings"))
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        medal_rail_go(state, NavTab::Settings, None);
                    }
                },
            );
        });
}

fn render_sidebar(ctx: &egui::Context, state: &mut RewindUiState) {
    if is_medal_theme() {
        render_sidebar_medal(ctx, state);
        return;
    }
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let medal = is_medal_theme();
    let total_clips = state.snapshot.clips.len();

    let side_frame = if medal {
        egui::Frame::none()
            .fill(MEDAL_BAR_BG)
            .stroke(Stroke::NONE)
            .inner_margin(Margin::symmetric(6.0, 12.0))
    } else {
        egui::Frame::none()
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE)
            .inner_margin(Margin::symmetric(8.0, 14.0))
    };

    egui::SidePanel::left("nav_sidebar")
        .exact_width(if medal { 54.0 } else { 58.0 })
        .resizable(false)
        .frame(side_frame)
        .show(ctx, |ui| {
            if medal {
                let clip = ui.clip_rect();
                ui.painter().line_segment(
                    [
                        Pos2::new(clip.right() - 0.5, clip.top()),
                        Pos2::new(clip.right() - 0.5, clip.bottom()),
                    ],
                    Stroke::new(1.0_f32, MEDAL_DIVIDER),
                );
            } else {
                let clip = ui.clip_rect();
                paint_swept_panel(ui.painter(), clip, sidebar_bg(), ui_pal_new().sidebar_bg);
                ui.painter().line_segment(
                    [
                        Pos2::new(clip.right() - 0.5, clip.top()),
                        Pos2::new(clip.right() - 0.5, clip.bottom()),
                    ],
                    Stroke::new(1.0_f32, border_col()),
                );
            }
            let blocked = state.edit_discard_prompt_open
                || state.trim_replace_confirm.is_some()
                || state.rename_modal_clip.is_some()
                || state.show_close_recording_notice
                || state.show_import_modal
                || !state.snapshot.config.onboarding_completed
                || state.force_onboarding_preview
                || state.tour_step.is_some();
            if blocked {
                ui.disable();
            }
            ui.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = 8.0;

                let lang = state.snapshot.config.language;
                let items = [
                    (NavTab::Home, UiIcon::Home, None, rewind::i18n::tr(lang, "Home")),
                    (
                        NavTab::AllClips,
                        UiIcon::Library,
                        if total_clips > 0 { Some(total_clips) } else { None },
                        rewind::i18n::tr(lang, "All Clips"),
                    ),
                    (NavTab::Favorites, UiIcon::StarOutline, None, rewind::i18n::tr(lang, "Favorites")),
                    (NavTab::Folders, UiIcon::Folder, None, rewind::i18n::tr(lang, "Folders")),
                ];

                for (tab, icon, badge, tip) in items {
                    let active = state.active_tab == tab;
                    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::click());
                    resp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tip)
                    });
                    let local_ac = sweep_color(rect.center(), accent.color());
                    let act_t = ui.ctx().animate_bool_with_time(
                        Id::new(("nav_act", tab as u64)),
                        active,
                        0.16,
                    );
                    let hov_t = ui.ctx().animate_bool_with_time(
                        Id::new(("nav_hov", tab as u64)),
                        !active && resp.hovered(),
                        0.12,
                    );
                    if hov_t > 0.01 {
                        let hb = nav_hover_bg();
                        ui.painter().rect_filled(
                            rect,
                            Rounding::same(9.0),
                            Color32::from_rgba_unmultiplied(
                                hb.r(),
                                hb.g(),
                                hb.b(),
                                ((hb.a() as f32) * hov_t) as u8,
                            ),
                        );
                    }
                    if act_t > 0.01 {
                        if medal {
                            ui.painter().rect_filled(
                                rect,
                                Rounding::same(10.0),
                                Color32::from_rgba_unmultiplied(
                                    42,
                                    45,
                                    53,
                                    (255.0 * act_t) as u8,
                                ),
                            );
                        } else {
                            ui.painter().rect_filled(
                                rect,
                                Rounding::same(9.0),
                                Color32::from_rgba_unmultiplied(
                                    local_ac.r(),
                                    local_ac.g(),
                                    local_ac.b(),
                                    (36.0 * act_t) as u8,
                                ),
                            );
                            ui.painter().rect_stroke(
                                rect,
                                Rounding::same(9.0),
                                Stroke::new(
                                    1.0_f32,
                                    Color32::from_rgba_unmultiplied(
                                        local_ac.r(),
                                        local_ac.g(),
                                        local_ac.b(),
                                        (96.0 * act_t) as u8,
                                    ),
                                ),
                            );
                        }
                    }

                    let icon_col = if active { local_ac } else if resp.hovered() { text_primary() } else { text_muted() };
                    paint_icon(ui.painter(), rect.shrink(10.0), icon, icon_col);

                    if !medal {
                        if let Some(count) = badge {
                            let b_pos = Pos2::new(rect.right() - 4.0, rect.top() + 5.0);
                            ui.painter().circle_filled(b_pos, 7.5, local_ac);
                            ui.painter().circle_stroke(b_pos, 7.5, Stroke::new(1.5_f32, sidebar_bg()));
                            ui.painter().text(
                                b_pos,
                                egui::Align2::CENTER_CENTER,
                                count.to_string(),
                                ui_semibold(9.0),
                                contrasting_fg(local_ac),
                            );
                        }
                    }

                    if resp
                        .on_hover_text(tip)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        if state.selected_clip_id.is_some() {
                            state.close_clip_modal();
                        }
                        state.navigate(tab);
                    }
                }

                let used_gb = state.used_storage_gb();
                let is_unlimited = state.snapshot.config.max_storage_gb == 0;
                let ring_vis = ui.ctx().animate_bool_with_time(
                    Id::new("sidebar_storage_ring_vis"),
                    !is_unlimited,
                    0.22,
                );
                let ring_slot_h = 64.0 * ring_vis;
                let avail = ui.available_height();
                let bottom_reserve = 52.0 + ring_slot_h;
                if avail > bottom_reserve {
                    ui.add_space(avail - bottom_reserve);
                }

                let last_max_id = Id::new("sidebar_last_max_gb");
                let display_max_gb = if !is_unlimited {
                    let v = state.snapshot.config.max_storage_gb;
                    ui.ctx().data_mut(|d| d.insert_temp(last_max_id, v));
                    v
                } else {
                    ui.ctx()
                        .data(|d| d.get_temp::<u32>(last_max_id))
                        .unwrap_or(100)
                        .max(1)
                };

                if ring_vis > 0.01 {
                    let (ring_rect, ring_resp) =
                        ui.allocate_exact_size(Vec2::new(44.0, 60.0 * ring_vis), Sense::click());
                    let ring_painter = ui.painter().with_clip_rect(ring_rect);
                    let ring_center = Pos2::new(ring_rect.center().x, ring_rect.top() + 16.0);
                    let ring_r = 12.5;
                    ring_painter.circle_stroke(
                        ring_center,
                        ring_r,
                        Stroke::new(2.8_f32, track_bg().gamma_multiply(ring_vis)),
                    );

                    let max_gb = display_max_gb.max(1) as f32;
                    let ratio = (used_gb / max_gb).clamp(0.0, 1.0);
                    if ratio > 0.005 {
                        let segs = 28;
                        let max_i = ((segs as f32) * ratio).ceil() as usize;
                        let mut arc_pts = Vec::with_capacity(max_i + 1);
                        for i in 0..=max_i {
                            let frac = (i as f32 / segs as f32).min(ratio);
                            let ang = -FRAC_PI_2 + frac * TAU;
                            arc_pts.push(Pos2::new(
                                ring_center.x + ang.cos() * ring_r,
                                ring_center.y + ang.sin() * ring_r,
                            ));
                        }
                        if arc_pts.len() >= 2 {
                            let ring_ac =
                                sweep_color(ring_center, accent.color()).gamma_multiply(ring_vis);
                            ring_painter
                                .add(Shape::line(arc_pts, Stroke::new(2.8_f32, ring_ac)));
                        }
                    }

                    let used_lbl = if used_gb < 1.0 {
                        format!("{:.1} GB", used_gb)
                    } else {
                        format!("{:.0} GB", used_gb)
                    };
                    let max_lbl = format!("{} GB", display_max_gb);
                    ring_painter.text(
                        Pos2::new(ring_rect.center().x, ring_rect.top() + 38.0),
                        egui::Align2::CENTER_CENTER,
                        &used_lbl,
                        FontId::proportional(10.5),
                        text_primary().gamma_multiply(ring_vis),
                    );
                    ring_painter.text(
                        Pos2::new(ring_rect.center().x, ring_rect.top() + 50.5),
                        egui::Align2::CENTER_CENTER,
                        &max_lbl,
                        FontId::proportional(9.5),
                        text_muted().gamma_multiply(ring_vis),
                    );
                    let storage_tip =
                        format!("{used_lbl} / {max_lbl}, {}", tr_ui("Open Storage Settings"));
                    ring_resp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &storage_tip)
                    });
                    if ring_resp
                        .on_hover_text(storage_tip)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        if state.selected_clip_id.is_some() {
                            state.close_clip_modal();
                        }
                        state.settings_category = SettingsCategory::Storage;
                        state.navigate(NavTab::Settings);
                    }
                    ui.add_space(4.0 * ring_vis);
                }

                let is_set = state.active_tab == NavTab::Settings;
                let (set_rect, set_resp) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::click());
                let gear_ac = sweep_color(set_rect.center(), accent.color());
                let set_act_t = ui.ctx().animate_bool_with_time(
                    Id::new("nav_set_act"),
                    is_set,
                    0.16,
                );
                let set_hov_t = ui.ctx().animate_bool_with_time(
                    Id::new("nav_set_hov"),
                    !is_set && set_resp.hovered(),
                    0.12,
                );
                if set_hov_t > 0.01 {
                    let hb = nav_hover_bg();
                    ui.painter().rect_filled(
                        set_rect,
                        Rounding::same(9.0),
                        Color32::from_rgba_unmultiplied(
                            hb.r(),
                            hb.g(),
                            hb.b(),
                            ((hb.a() as f32) * set_hov_t) as u8,
                        ),
                    );
                }
                if set_act_t > 0.01 {
                    if medal {
                        ui.painter().rect_filled(
                            set_rect,
                            Rounding::same(10.0),
                            Color32::from_rgba_unmultiplied(
                                42,
                                45,
                                53,
                                (255.0 * set_act_t) as u8,
                            ),
                        );
                    } else {
                        let sbg = sweep_soft_bg(set_rect.center(), accent.color());
                        ui.painter().rect_filled(
                            set_rect,
                            Rounding::same(9.0),
                            Color32::from_rgba_unmultiplied(
                                sbg.r(),
                                sbg.g(),
                                sbg.b(),
                                ((sbg.a() as f32) * set_act_t) as u8,
                            ),
                        );
                        ui.painter().rect_stroke(
                            set_rect,
                            Rounding::same(9.0),
                            Stroke::new(
                                1.0_f32,
                                Color32::from_rgba_unmultiplied(
                                    gear_ac.r(),
                                    gear_ac.g(),
                                    gear_ac.b(),
                                    (255.0 * set_act_t) as u8,
                                ),
                            ),
                        );
                    }
                }
                paint_icon(
                    ui.painter(),
                    set_rect.shrink(10.0),
                    UiIcon::Gear,
                    if is_set { gear_ac } else { text_muted() },
                );
                if set_resp
                    .on_hover_text(tr_ui("Settings"))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    if state.selected_clip_id.is_some() {
                        state.close_clip_modal();
                    }
                    state.navigate(NavTab::Settings);
                }
            });
        });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MedalFilterSegment {
    Recent,
    Favorites,
    Longest,
    Largest,
}

impl MedalFilterSegment {
    const ALL: [MedalFilterSegment; 4] = [
        MedalFilterSegment::Recent,
        MedalFilterSegment::Favorites,
        MedalFilterSegment::Longest,
        MedalFilterSegment::Largest,
    ];

    fn label(self) -> &'static str {
        match self {
            MedalFilterSegment::Recent => "Recent",
            MedalFilterSegment::Favorites => "Favorites",
            MedalFilterSegment::Longest => "Longest",
            MedalFilterSegment::Largest => "Largest",
        }
    }
}

fn medal_favorites_active(state: &RewindUiState) -> bool {
    state.active_tab == NavTab::Favorites || state.filter_pill == FilterPill::Favorites
}

fn medal_active_segment(state: &RewindUiState) -> MedalFilterSegment {
    if medal_favorites_active(state) {
        return MedalFilterSegment::Favorites;
    }
    match state.sort_order {
        SortOrder::Longest => MedalFilterSegment::Longest,
        SortOrder::Largest => MedalFilterSegment::Largest,
        SortOrder::Newest | SortOrder::Oldest => MedalFilterSegment::Recent,
    }
}

fn medal_select_segment(state: &mut RewindUiState, segment: MedalFilterSegment) {
    match segment {
        MedalFilterSegment::Recent => {
            if state.active_tab == NavTab::Favorites {
                state.navigate(NavTab::AllClips);
            }
            if state.filter_pill == FilterPill::Favorites {
                state.filter_pill = FilterPill::AllClips;
            }
            state.sort_order = SortOrder::Newest;
        }
        MedalFilterSegment::Favorites => {
            state.filter_pill = FilterPill::Favorites;
            state.sort_order = SortOrder::Newest;
        }
        MedalFilterSegment::Longest => {
            if state.active_tab == NavTab::Favorites {
                state.navigate(NavTab::AllClips);
            }
            if state.filter_pill == FilterPill::Favorites {
                state.filter_pill = FilterPill::AllClips;
            }
            state.sort_order = SortOrder::Longest;
        }
        MedalFilterSegment::Largest => {
            if state.active_tab == NavTab::Favorites {
                state.navigate(NavTab::AllClips);
            }
            if state.filter_pill == FilterPill::Favorites {
                state.filter_pill = FilterPill::AllClips;
            }
            state.sort_order = SortOrder::Largest;
        }
    }
}

fn medal_select_game_tab(state: &mut RewindUiState, pill: FilterPill) {
    if state.active_tab == NavTab::Favorites {
        state.navigate(NavTab::AllClips);
    }
    state.filter_pill = pill;
}

fn medal_show_favorites_section(
    filter_pill: &FilterPill,
    active_tab: NavTab,
    clips: &[ClipRecord],
) -> bool {
    active_tab != NavTab::Favorites
        && *filter_pill != FilterPill::Favorites
        && clips.iter().any(|clip| clip.favorite)
}

fn medal_cover_uv(tex_size: Vec2, target: Vec2) -> Rect {
    if tex_size.x <= 0.0 || tex_size.y <= 0.0 || target.x <= 0.0 || target.y <= 0.0 {
        return Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    }
    let src_aspect = tex_size.x / tex_size.y;
    let dst_aspect = target.x / target.y;
    if (src_aspect - dst_aspect).abs() < 0.01 {
        return Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    }
    if src_aspect > dst_aspect {
        let w = dst_aspect / src_aspect;
        let pad = (1.0 - w) * 0.5;
        Rect::from_min_max(Pos2::new(pad, 0.0), Pos2::new(1.0 - pad, 1.0))
    } else {
        let h = src_aspect / dst_aspect;
        let pad = (1.0 - h) * 0.5;
        Rect::from_min_max(Pos2::new(0.0, pad), Pos2::new(1.0, 1.0 - pad))
    }
}

fn paint_medal_game_icon(
    ui: &mut Ui,
    state: &mut RewindUiState,
    rect: Rect,
    game: &str,
    accent: Color32,
    tile: bool,
) {
    if tile {
        ui.painter().rect_filled(rect, Rounding::same(8.0), MEDAL_TILE_BG);
        if game.eq_ignore_ascii_case("Desktop") {
            paint_icon(
                ui.painter(),
                rect.shrink(6.0),
                UiIcon::Monitor,
                MEDAL_TOP_SECONDARY,
            );
        } else {
            let tex = state.get_or_fetch_game_icon(ui.ctx(), game);
            let padded = state.game_icon_padded.contains(game);
            if let Some(tex) = tex {
                if padded {
                    paint_rounded_image(
                        ui.painter(),
                        tex.id(),
                        rect.shrink(6.0),
                        Rounding::same(4.0),
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                } else {
                    let uv = medal_cover_uv(tex.size_vec2(), rect.size());
                    paint_rounded_image(
                        ui.painter(),
                        tex.id(),
                        rect,
                        Rounding::same(8.0),
                        uv,
                        Color32::WHITE,
                    );
                }
            } else {
                let ch = game
                    .chars()
                    .find(|c| c.is_alphanumeric())
                    .map(|c| c.to_ascii_uppercase())
                    .unwrap_or('G');
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    ch.to_string(),
                    FontId::proportional(14.0),
                    accent,
                );
            }
        }
        ui.painter().rect_stroke(
            rect,
            Rounding::same(8.0),
            Stroke::new(1.0_f32, MEDAL_TILE_RIM),
        );
        return;
    }
    if game.eq_ignore_ascii_case("Desktop") {
        paint_icon(
            ui.painter(),
            rect,
            UiIcon::Monitor,
            MEDAL_MUTED,
        );
        return;
    }
    let tex = state.get_or_fetch_game_icon(ui.ctx(), game);
    let padded = state.game_icon_padded.contains(game);
    if let Some(tex) = tex {
        let uv = if padded {
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))
        } else {
            medal_cover_uv(tex.size_vec2(), rect.size())
        };
        paint_rounded_image(
            ui.painter(),
            tex.id(),
            rect,
            Rounding::same(3.0),
            uv,
            Color32::WHITE,
        );
        return;
    }
    ui.painter()
        .rect_filled(rect, Rounding::same(3.0), MEDAL_TILE_BG);
    let ch = game
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .unwrap_or('G');
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        ch.to_string(),
        FontId::proportional(9.0),
        accent,
    );
}

fn render_medal_filter_strip(ui: &mut Ui, state: &mut RewindUiState) {
    let games = state.dynamic_games();
    let strip_w = ui.available_width();
    let (strip_rect, _) = ui.allocate_exact_size(Vec2::new(strip_w, 40.0), Sense::hover());
    let bottom = strip_rect.bottom();
    ui.painter().line_segment(
        [
            Pos2::new(strip_rect.left(), bottom - 0.5),
            Pos2::new(strip_rect.right(), bottom - 0.5),
        ],
        Stroke::new(1.0_f32, MEDAL_LIB_DIVIDER),
    );

    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(strip_rect), |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 20.0;
            let fav_active = medal_favorites_active(state);
            let tab_font = medal_semibold(13.5);
            let tab_font_active = medal_semibold(13.5);

            let mut active_tab_span: Option<(f32, f32)> = None;
            let all_label = tr_ui("All Clips").to_owned();
            let all_tw = ui
                .painter()
                .layout_no_wrap(all_label.clone(), tab_font_active.clone(), MEDAL_PRIMARY)
                .size()
                .x;
            let (all_rect, all_resp) = ui.allocate_exact_size(
                Vec2::new(all_tw.max(44.0), 40.0),
                Sense::click(),
            );
            all_resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &all_label)
            });
            let all_active = !fav_active && state.filter_pill == FilterPill::AllClips;
            let all_col = if all_active {
                Color32::WHITE
            } else if all_resp.hovered() {
                MEDAL_PRIMARY
            } else {
                MEDAL_MUTED
            };
            ui.painter().text(
                Pos2::new(all_rect.left(), all_rect.center().y),
                egui::Align2::LEFT_CENTER,
                &all_label,
                if all_active { tab_font_active.clone() } else { tab_font.clone() },
                all_col,
            );
            if all_active {
                active_tab_span = Some((all_rect.left(), all_rect.left() + all_tw));
            }
            if all_resp
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                medal_select_game_tab(state, FilterPill::AllClips);
            }
            ui.painter().circle_filled(
                Pos2::new(all_rect.right() + 10.0, all_rect.center().y),
                1.5,
                MEDAL_DIM,
            );

            for game in games.iter().take(6) {
                let label = truncate_text(&game.name, 16);
                let tw = ui
                    .painter()
                    .layout_no_wrap(label.clone(), tab_font_active.clone(), MEDAL_PRIMARY)
                    .size()
                    .x;
                let tab_w = 14.0 + 6.0 + tw;
                let (rect, resp) =
                    ui.allocate_exact_size(Vec2::new(tab_w, 40.0), Sense::click());
                resp.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &label)
                });
                let active = !fav_active
                    && matches!(&state.filter_pill, FilterPill::Game(g) if g == &game.name);
                let col = if active {
                    Color32::WHITE
                } else if resp.hovered() {
                    MEDAL_PRIMARY
                } else {
                    MEDAL_MUTED
                };
                let icon_r = Rect::from_center_size(
                    Pos2::new(rect.left() + 7.0, rect.center().y),
                    Vec2::splat(14.0),
                );
                paint_medal_game_icon(
                    ui,
                    state,
                    icon_r,
                    &game.name,
                    MEDAL_PRIMARY,
                    false,
                );
                ui.painter().text(
                    Pos2::new(rect.left() + 20.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    label,
                    if active { tab_font_active.clone() } else { tab_font.clone() },
                    col,
                );
                if active {
                    active_tab_span = Some((rect.left(), rect.right()));
                }
                if resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    medal_select_game_tab(state, FilterPill::Game(game.name.clone()));
                }
            }
            if let Some((tx0, tx1)) = active_tab_span {
                let ux0 = ui
                    .ctx()
                    .animate_value_with_time(Id::new("medal_tab_ux0"), tx0, 0.16);
                let ux1 = ui
                    .ctx()
                    .animate_value_with_time(Id::new("medal_tab_ux1"), tx1, 0.16);
                ui.painter().rect_filled(
                    Rect::from_min_max(Pos2::new(ux0, bottom - 2.0), Pos2::new(ux1, bottom)),
                    Rounding::ZERO,
                    Color32::WHITE,
                );
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let font = FontId::proportional(13.5);
                let seg_font_active = medal_semibold(13.5);
                let mut seg_widths = [0.0_f32; 4];
                let mut inner_w = 0.0_f32;
                for (i, seg) in MedalFilterSegment::ALL.iter().enumerate() {
                    let tw = ui
                        .painter()
                        .layout_no_wrap(
                            tr_ui(seg.label()).to_owned(),
                            seg_font_active.clone(),
                            MEDAL_MUTED,
                        )
                        .size()
                        .x;
                    seg_widths[i] = tw + 20.0;
                    inner_w += seg_widths[i];
                }
                let group_w = inner_w + 6.0;
                let (group_rect, _) = ui.allocate_exact_size(
                    Vec2::new(group_w, 28.0),
                    Sense::hover(),
                );
                ui.painter()
                    .rect_filled(group_rect, Rounding::same(6.0), MEDAL_SEG_BG);
                ui.painter().rect_stroke(
                    group_rect,
                    Rounding::same(6.0),
                    Stroke::new(1.0_f32, MEDAL_SEG_BORDER),
                );
                let active_seg = medal_active_segment(state);
                let mut clicked_seg = None;
                let mut seg_rects = Vec::with_capacity(4);
                let mut active_span = (group_rect.left() + 3.0, group_rect.left() + 3.0 + seg_widths[0]);
                let mut sx = group_rect.left() + 3.0;
                for (i, seg) in MedalFilterSegment::ALL.iter().enumerate() {
                    let seg_rect = Rect::from_min_size(
                        Pos2::new(sx, group_rect.top() + 3.0),
                        Vec2::new(seg_widths[i], 22.0),
                    );
                    if active_seg == *seg {
                        active_span = (seg_rect.left(), seg_rect.right());
                    }
                    seg_rects.push((i, *seg, seg_rect));
                    sx += seg_widths[i];
                }
                let px0 = ui.ctx().animate_value_with_time(
                    Id::new("medal_seg_px0"),
                    active_span.0,
                    0.16,
                );
                let px1 = ui.ctx().animate_value_with_time(
                    Id::new("medal_seg_px1"),
                    active_span.1,
                    0.16,
                );
                let glide_rect = Rect::from_min_max(
                    Pos2::new(px0, group_rect.top() + 3.0),
                    Pos2::new(px1, group_rect.bottom() - 3.0),
                );
                ui.painter()
                    .rect_filled(glide_rect, Rounding::same(4.0), MEDAL_SEG_ACTIVE);
                for (i, seg, seg_rect) in seg_rects {
                    let seg_resp = ui.interact(
                        seg_rect,
                        Id::new(("medal_sort_seg", i)),
                        Sense::click(),
                    );
                    let active = active_seg == seg;
                    if !active && seg_resp.hovered() {
                        ui.painter().rect_filled(
                            seg_rect,
                            Rounding::same(4.0),
                            Color32::from_rgba_unmultiplied(0x28, 0x28, 0x29, 180),
                        );
                    }
                    ui.painter().text(
                        seg_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        tr_ui(seg.label()),
                        if active {
                            seg_font_active.clone()
                        } else {
                            font.clone()
                        },
                        if active || seg_resp.hovered() {
                            MEDAL_PRIMARY
                        } else {
                            MEDAL_MUTED
                        },
                    );
                    if seg_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        clicked_seg = Some(seg);
                    }
                }
                if let Some(seg) = clicked_seg {
                    medal_select_segment(state, seg);
                }
                let filter_label = tr_ui("Filter by:");
                let lw = ui
                    .painter()
                    .layout_no_wrap(
                        filter_label.to_owned(),
                        font.clone(),
                        MEDAL_FILTER_LABEL,
                    )
                    .size()
                    .x;
                let (label_rect, _) =
                    ui.allocate_exact_size(Vec2::new(lw, 28.0), Sense::hover());
                ui.painter().text(
                    Pos2::new(label_rect.left(), label_rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    filter_label,
                    font,
                    MEDAL_FILTER_LABEL,
                );
            });
        });
    });
}

struct MedalGridCtx<'a> {
    clips: &'a [ClipRecord],
    now_unix: i64,
    now_secs: f64,
    selection_active: bool,
    ctrl_held: bool,
    shift_held: bool,
}

#[derive(Clone, Copy)]
struct MedalCardSlot {
    idx: usize,
    salt: &'static str,
    mark_tour: bool,
}

struct MedalGridConfig {
    salt: &'static str,
    row_gap: f32,
    mark_tour: bool,
    virtualize: bool,
    cols: usize,
}

const MEDAL_SVG_VOL_HIGH_VERTS: &[[f32; 2]] = &[[3.00, 9.00], [5.00, 9.00], [5.00, 15.00], [3.00, 15.00], [2.92, 15.00], [2.84, 14.99], [2.77, 14.97], [2.69, 14.95], [2.62, 14.93], [2.55, 14.89], [2.48, 14.85], [2.41, 14.81], [2.35, 14.76], [2.29, 14.71], [2.24, 14.65], [2.19, 14.59], [2.15, 14.52], [2.11, 14.46], [2.08, 14.38], [2.05, 14.31], [2.03, 14.24], [2.01, 14.16], [2.00, 14.08], [2.00, 14.00], [2.00, 10.00], [2.00, 9.92], [2.01, 9.84], [2.03, 9.77], [2.05, 9.69], [2.08, 9.62], [2.11, 9.55], [2.15, 9.48], [2.19, 9.41], [2.24, 9.35], [2.29, 9.29], [2.35, 9.24], [2.41, 9.19], [2.48, 9.15], [2.55, 9.11], [2.62, 9.08], [2.69, 9.05], [2.77, 9.03], [2.84, 9.01], [2.92, 9.00], [6.50, 9.00], [11.36, 5.23], [11.40, 5.20], [11.45, 5.16], [11.50, 5.13], [11.55, 5.11], [11.60, 5.08], [11.65, 5.06], [11.71, 5.04], [11.76, 5.03], [11.82, 5.02], [11.87, 5.01], [11.93, 5.00], [11.99, 5.00], [12.04, 5.00], [12.10, 5.00], [12.15, 5.01], [12.21, 5.02], [12.27, 5.04], [12.32, 5.05], [12.37, 5.07], [12.42, 5.09], [12.48, 5.12], [12.52, 5.15], [12.57, 5.18], [12.62, 5.21], [12.66, 5.25], [12.70, 5.29], [12.74, 5.33], [12.78, 5.37], [12.81, 5.42], [12.84, 5.46], [12.87, 5.51], [12.90, 5.56], [12.92, 5.62], [12.94, 5.67], [12.96, 5.72], [12.97, 5.78], [12.99, 5.83], [12.99, 5.89], [13.00, 5.94], [13.00, 6.00], [13.00, 18.00], [13.00, 18.06], [12.99, 18.12], [12.99, 18.17], [12.97, 18.23], [12.96, 18.28], [12.94, 18.34], [12.92, 18.39], [12.90, 18.44], [12.87, 18.49], [12.84, 18.54], [12.81, 18.59], [12.78, 18.63], [12.74, 18.67], [12.70, 18.72], [12.66, 18.75], [12.62, 18.79], [12.57, 18.82], [12.52, 18.85], [12.48, 18.88], [12.42, 18.91], [12.37, 18.93], [12.32, 18.95], [12.27, 18.97], [12.21, 18.98], [12.15, 18.99], [12.10, 19.00], [12.04, 19.00], [11.99, 19.00], [11.93, 19.00], [11.87, 19.00], [11.82, 18.99], [11.76, 18.97], [11.71, 18.96], [11.65, 18.94], [11.60, 18.92], [11.55, 18.90], [11.50, 18.87], [11.45, 18.84], [11.40, 18.81], [11.36, 18.77], [6.50, 15.00], [16.95, 16.75], [16.91, 16.75], [16.87, 16.75], [16.83, 16.74], [16.79, 16.73], [16.75, 16.72], [16.71, 16.71], [16.67, 16.69], [16.63, 16.68], [16.60, 16.66], [16.56, 16.64], [16.53, 16.62], [16.49, 16.59], [16.46, 16.56], [16.43, 16.54], [16.40, 16.51], [16.37, 16.47], [16.35, 16.44], [16.33, 16.41], [16.30, 16.37], [16.28, 16.34], [16.27, 16.30], [16.25, 16.26], [16.24, 16.22], [16.23, 16.18], [16.22, 16.14], [16.21, 16.10], [16.21, 16.06], [16.20, 16.02], [16.21, 15.97], [16.21, 15.93], [16.21, 15.89], [16.22, 15.85], [16.23, 15.81], [16.24, 15.77], [16.25, 15.73], [16.27, 15.69], [16.29, 15.66], [16.31, 15.62], [16.33, 15.58], [16.35, 15.55], [16.57, 15.24], [16.77, 14.91], [16.95, 14.57], [17.10, 14.23], [17.23, 13.87], [17.34, 13.51], [17.42, 13.14], [17.48, 12.76], [17.52, 12.38], [17.53, 12.00], [17.52, 11.62], [17.48, 11.24], [17.42, 10.86], [17.34, 10.49], [17.23, 10.13], [17.10, 9.77], [16.95, 9.43], [16.77, 9.09], [16.57, 8.76], [16.35, 8.45], [16.32, 8.40], [16.29, 8.35], [16.27, 8.30], [16.24, 8.24], [16.23, 8.19], [16.22, 8.13], [16.21, 8.07], [16.20, 8.01], [16.21, 7.95], [16.21, 7.89], [16.22, 7.84], [16.24, 7.78], [16.26, 7.72], [16.28, 7.67], [16.31, 7.62], [16.34, 7.57], [16.38, 7.52], [16.42, 7.48], [16.46, 7.44], [16.50, 7.40], [16.55, 7.37], [16.60, 7.34], [16.66, 7.31], [16.71, 7.29], [16.77, 7.27], [16.83, 7.26], [16.88, 7.25], [16.94, 7.25], [17.00, 7.25], [17.06, 7.26], [17.12, 7.27], [17.18, 7.28], [17.23, 7.30], [17.29, 7.33], [17.34, 7.35], [17.39, 7.39], [17.43, 7.42], [17.48, 7.46], [17.52, 7.50], [17.55, 7.55], [18.08, 8.37], [18.50, 9.23], [18.79, 10.13], [18.97, 11.06], [19.02, 12.00], [18.97, 12.94], [18.79, 13.87], [18.50, 14.77], [18.08, 15.63], [17.55, 16.45], [17.51, 16.51], [17.46, 16.56], [17.40, 16.60], [17.34, 16.64], [17.28, 16.67], [17.22, 16.70], [17.16, 16.72], [17.09, 16.74], [17.02, 16.75], [18.78, 19.25], [18.74, 19.25], [18.70, 19.25], [18.66, 19.24], [18.62, 19.23], [18.58, 19.22], [18.54, 19.21], [18.50, 19.19], [18.46, 19.18], [18.42, 19.16], [18.39, 19.14], [18.35, 19.12], [18.32, 19.09], [18.29, 19.06], [18.26, 19.04], [18.23, 19.01], [18.20, 18.97], [18.18, 18.94], [18.15, 18.91], [18.13, 18.87], [18.11, 18.84], [18.09, 18.80], [18.08, 18.76], [18.07, 18.72], [18.05, 18.68], [18.05, 18.64], [18.04, 18.60], [18.03, 18.56], [18.03, 18.52], [18.03, 18.47], [18.04, 18.43], [18.04, 18.39], [18.05, 18.35], [18.06, 18.31], [18.07, 18.27], [18.08, 18.23], [18.10, 18.19], [18.12, 18.16], [18.14, 18.12], [18.16, 18.08], [18.18, 18.05], [18.90, 16.94], [19.46, 15.77], [19.86, 14.54], [20.11, 13.28], [20.19, 12.00], [20.11, 10.72], [19.86, 9.46], [19.46, 8.23], [18.90, 7.06], [18.18, 5.95], [18.15, 5.90], [18.12, 5.85], [18.09, 5.80], [18.07, 5.74], [18.06, 5.69], [18.04, 5.63], [18.04, 5.57], [18.03, 5.51], [18.03, 5.45], [18.04, 5.39], [18.05, 5.34], [18.07, 5.28], [18.09, 5.22], [18.11, 5.17], [18.14, 5.12], [18.17, 5.07], [18.20, 5.02], [18.24, 4.98], [18.29, 4.94], [18.33, 4.90], [18.38, 4.87], [18.43, 4.84], [18.49, 4.81], [18.54, 4.79], [18.60, 4.77], [18.65, 4.76], [18.71, 4.75], [18.77, 4.75], [18.83, 4.75], [18.89, 4.76], [18.95, 4.77], [19.00, 4.78], [19.06, 4.80], [19.11, 4.83], [19.16, 4.85], [19.21, 4.89], [19.26, 4.92], [19.30, 4.96], [19.35, 5.00], [19.38, 5.05], [20.21, 6.32], [20.86, 7.67], [21.32, 9.08], [21.59, 10.53], [21.69, 12.00], [21.59, 13.47], [21.32, 14.92], [20.86, 16.33], [20.21, 17.68], [19.38, 18.95], [19.34, 19.01], [19.29, 19.06], [19.23, 19.10], [19.18, 19.14], [19.12, 19.17], [19.05, 19.20], [18.99, 19.22], [18.92, 19.24], [18.85, 19.25]];
const MEDAL_SVG_VOL_HIGH_TRIS: &[u32] = &[43, 0, 1, 43, 1, 2, 43, 2, 3, 43, 3, 4, 43, 4, 5, 43, 5, 6, 43, 6, 7, 43, 7, 8, 43, 8, 9, 43, 9, 10, 43, 10, 11, 43, 11, 12, 43, 12, 13, 43, 13, 14, 43, 14, 15, 43, 15, 16, 43, 16, 17, 43, 17, 18, 43, 18, 19, 43, 19, 20, 43, 20, 21, 43, 21, 22, 43, 22, 23, 43, 23, 24, 43, 24, 25, 43, 25, 26, 43, 26, 27, 43, 27, 28, 43, 28, 29, 43, 29, 30, 43, 30, 31, 43, 31, 32, 43, 32, 33, 43, 33, 34, 43, 34, 35, 43, 35, 36, 43, 36, 37, 43, 37, 38, 43, 38, 39, 43, 39, 40, 43, 40, 41, 41, 42, 43, 127, 44, 45, 127, 45, 46, 127, 46, 47, 127, 47, 48, 127, 48, 49, 127, 49, 50, 127, 50, 51, 127, 51, 52, 127, 52, 53, 127, 53, 54, 127, 54, 55, 127, 55, 56, 127, 56, 57, 127, 57, 58, 127, 58, 59, 127, 59, 60, 127, 60, 61, 127, 61, 62, 127, 62, 63, 127, 63, 64, 127, 64, 65, 127, 65, 66, 127, 66, 67, 127, 67, 68, 127, 68, 69, 127, 69, 70, 127, 70, 71, 127, 71, 72, 127, 72, 73, 127, 73, 74, 127, 74, 75, 127, 75, 76, 127, 76, 77, 127, 77, 78, 127, 78, 79, 127, 79, 80, 127, 80, 81, 127, 81, 82, 127, 82, 83, 127, 83, 84, 127, 84, 85, 127, 85, 86, 127, 86, 87, 127, 87, 88, 127, 88, 89, 127, 89, 90, 127, 90, 91, 127, 91, 92, 127, 92, 93, 127, 93, 94, 127, 94, 95, 127, 95, 96, 127, 96, 97, 127, 97, 98, 127, 98, 99, 127, 99, 100, 127, 100, 101, 127, 101, 102, 127, 102, 103, 127, 103, 104, 127, 104, 105, 127, 105, 106, 127, 106, 107, 127, 107, 108, 127, 108, 109, 127, 109, 110, 127, 110, 111, 127, 111, 112, 127, 112, 113, 127, 113, 114, 127, 114, 115, 127, 115, 116, 127, 116, 117, 127, 117, 118, 127, 118, 119, 127, 119, 120, 127, 120, 121, 127, 121, 122, 127, 122, 123, 127, 123, 124, 124, 125, 126, 124, 126, 127, 247, 128, 129, 247, 129, 130, 247, 130, 131, 247, 131, 132, 247, 132, 133, 247, 133, 134, 247, 134, 135, 247, 135, 136, 247, 136, 137, 247, 137, 138, 247, 138, 139, 247, 139, 140, 247, 140, 141, 247, 141, 142, 247, 142, 143, 247, 143, 144, 247, 144, 145, 247, 145, 146, 247, 146, 147, 247, 147, 148, 247, 148, 149, 247, 149, 150, 247, 150, 151, 247, 151, 152, 247, 152, 153, 247, 153, 154, 247, 154, 155, 247, 155, 156, 247, 156, 157, 247, 157, 158, 247, 158, 159, 247, 159, 160, 247, 160, 161, 247, 161, 162, 247, 162, 163, 247, 163, 164, 247, 164, 165, 247, 165, 166, 247, 166, 167, 247, 167, 168, 247, 168, 169, 247, 169, 170, 247, 170, 171, 247, 171, 172, 247, 172, 173, 247, 173, 174, 247, 174, 175, 247, 175, 176, 187, 188, 189, 187, 189, 190, 187, 190, 191, 187, 191, 192, 187, 192, 193, 186, 187, 193, 186, 193, 194, 186, 194, 195, 186, 195, 196, 186, 196, 197, 185, 186, 197, 185, 197, 198, 185, 198, 199, 185, 199, 200, 184, 185, 200, 184, 200, 201, 184, 201, 202, 184, 202, 203, 183, 184, 203, 183, 203, 204, 183, 204, 205, 183, 205, 206, 183, 206, 207, 182, 183, 207, 182, 207, 208, 182, 208, 209, 182, 209, 210, 182, 210, 211, 181, 182, 211, 181, 211, 212, 181, 212, 213, 181, 213, 214, 181, 214, 215, 180, 181, 215, 180, 215, 216, 180, 216, 217, 180, 217, 218, 180, 218, 219, 179, 180, 219, 179, 219, 220, 179, 220, 221, 179, 221, 222, 179, 222, 223, 179, 223, 224, 178, 179, 224, 178, 224, 225, 178, 225, 226, 178, 226, 227, 178, 227, 228, 178, 228, 229, 177, 178, 229, 176, 177, 229, 247, 176, 229, 247, 229, 230, 247, 230, 231, 247, 231, 232, 247, 232, 233, 247, 233, 234, 247, 234, 235, 247, 235, 236, 247, 236, 237, 247, 237, 238, 247, 238, 239, 247, 239, 240, 247, 240, 241, 247, 241, 242, 247, 242, 243, 247, 243, 244, 247, 244, 245, 245, 246, 247, 357, 248, 249, 357, 249, 250, 357, 250, 251, 357, 251, 252, 357, 252, 253, 357, 253, 254, 357, 254, 255, 357, 255, 256, 357, 256, 257, 357, 257, 258, 357, 258, 259, 357, 259, 260, 357, 260, 261, 357, 261, 262, 357, 262, 263, 357, 263, 264, 357, 264, 265, 357, 265, 266, 357, 266, 267, 357, 267, 268, 357, 268, 269, 357, 269, 270, 357, 270, 271, 357, 271, 272, 357, 272, 273, 357, 273, 274, 357, 274, 275, 357, 275, 276, 357, 276, 277, 357, 277, 278, 357, 278, 279, 357, 279, 280, 357, 280, 281, 357, 281, 282, 357, 282, 283, 357, 283, 284, 357, 284, 285, 357, 285, 286, 357, 286, 287, 357, 287, 288, 357, 288, 289, 357, 289, 290, 357, 290, 291, 298, 299, 300, 297, 298, 300, 297, 300, 301, 297, 301, 302, 297, 302, 303, 297, 303, 304, 297, 304, 305, 297, 305, 306, 297, 306, 307, 297, 307, 308, 297, 308, 309, 297, 309, 310, 296, 297, 310, 296, 310, 311, 296, 311, 312, 296, 312, 313, 296, 313, 314, 296, 314, 315, 296, 315, 316, 296, 316, 317, 296, 317, 318, 296, 318, 319, 295, 296, 319, 295, 319, 320, 295, 320, 321, 295, 321, 322, 295, 322, 323, 295, 323, 324, 295, 324, 325, 295, 325, 326, 295, 326, 327, 295, 327, 328, 295, 328, 329, 295, 329, 330, 294, 295, 330, 294, 330, 331, 294, 331, 332, 294, 332, 333, 294, 333, 334, 294, 334, 335, 294, 335, 336, 294, 336, 337, 294, 337, 338, 294, 338, 339, 293, 294, 339, 293, 339, 340, 292, 293, 340, 292, 340, 341, 291, 292, 341, 357, 291, 341, 357, 341, 342, 357, 342, 343, 357, 343, 344, 357, 344, 345, 357, 345, 346, 357, 346, 347, 357, 347, 348, 357, 348, 349, 357, 349, 350, 357, 350, 351, 357, 351, 352, 357, 352, 353, 357, 353, 354, 357, 354, 355, 355, 356, 357];
const MEDAL_SVG_VOL_MUTED_VERTS: &[[f32; 2]] = &[[3.00, 9.00], [5.00, 9.00], [5.00, 15.00], [3.00, 15.00], [2.92, 15.00], [2.84, 14.99], [2.77, 14.97], [2.69, 14.95], [2.62, 14.93], [2.55, 14.89], [2.48, 14.85], [2.41, 14.81], [2.35, 14.76], [2.29, 14.71], [2.24, 14.65], [2.19, 14.59], [2.15, 14.52], [2.11, 14.46], [2.08, 14.38], [2.05, 14.31], [2.03, 14.24], [2.01, 14.16], [2.00, 14.08], [2.00, 14.00], [2.00, 10.00], [2.00, 9.92], [2.01, 9.84], [2.03, 9.77], [2.05, 9.69], [2.08, 9.62], [2.11, 9.55], [2.15, 9.48], [2.19, 9.41], [2.24, 9.35], [2.29, 9.29], [2.35, 9.24], [2.41, 9.19], [2.48, 9.15], [2.55, 9.11], [2.62, 9.08], [2.69, 9.05], [2.77, 9.03], [2.84, 9.01], [2.92, 9.00], [6.50, 9.00], [11.36, 5.23], [11.40, 5.20], [11.45, 5.16], [11.50, 5.13], [11.55, 5.11], [11.60, 5.08], [11.65, 5.06], [11.71, 5.04], [11.76, 5.03], [11.82, 5.02], [11.87, 5.01], [11.93, 5.00], [11.99, 5.00], [12.04, 5.00], [12.10, 5.00], [12.15, 5.01], [12.21, 5.02], [12.27, 5.04], [12.32, 5.05], [12.37, 5.07], [12.42, 5.09], [12.48, 5.12], [12.52, 5.15], [12.57, 5.18], [12.62, 5.21], [12.66, 5.25], [12.70, 5.29], [12.74, 5.33], [12.78, 5.37], [12.81, 5.42], [12.84, 5.46], [12.87, 5.51], [12.90, 5.56], [12.92, 5.62], [12.94, 5.67], [12.96, 5.72], [12.97, 5.78], [12.99, 5.83], [12.99, 5.89], [13.00, 5.94], [13.00, 6.00], [13.00, 18.00], [13.00, 18.06], [12.99, 18.12], [12.99, 18.17], [12.97, 18.23], [12.96, 18.28], [12.94, 18.34], [12.92, 18.39], [12.90, 18.44], [12.87, 18.49], [12.84, 18.54], [12.81, 18.59], [12.78, 18.63], [12.74, 18.67], [12.70, 18.72], [12.66, 18.75], [12.62, 18.79], [12.57, 18.82], [12.52, 18.85], [12.48, 18.88], [12.42, 18.91], [12.37, 18.93], [12.32, 18.95], [12.27, 18.97], [12.21, 18.98], [12.15, 18.99], [12.10, 19.00], [12.04, 19.00], [11.99, 19.00], [11.93, 19.00], [11.87, 19.00], [11.82, 18.99], [11.76, 18.97], [11.71, 18.96], [11.65, 18.94], [11.60, 18.92], [11.55, 18.90], [11.50, 18.87], [11.45, 18.84], [11.40, 18.81], [11.36, 18.77], [6.50, 15.00], [19.88, 12.54], [22.00, 14.66], [20.59, 16.07], [18.46, 13.95], [16.34, 16.07], [14.93, 14.66], [17.05, 12.54], [14.93, 10.41], [16.34, 9.00], [18.46, 11.12], [20.59, 9.00], [22.00, 10.41]];
const MEDAL_SVG_VOL_MUTED_TRIS: &[u32] = &[43, 0, 1, 43, 1, 2, 43, 2, 3, 43, 3, 4, 43, 4, 5, 43, 5, 6, 43, 6, 7, 43, 7, 8, 43, 8, 9, 43, 9, 10, 43, 10, 11, 43, 11, 12, 43, 12, 13, 43, 13, 14, 43, 14, 15, 43, 15, 16, 43, 16, 17, 43, 17, 18, 43, 18, 19, 43, 19, 20, 43, 20, 21, 43, 21, 22, 43, 22, 23, 43, 23, 24, 43, 24, 25, 43, 25, 26, 43, 26, 27, 43, 27, 28, 43, 28, 29, 43, 29, 30, 43, 30, 31, 43, 31, 32, 43, 32, 33, 43, 33, 34, 43, 34, 35, 43, 35, 36, 43, 36, 37, 43, 37, 38, 43, 38, 39, 43, 39, 40, 43, 40, 41, 41, 42, 43, 127, 44, 45, 127, 45, 46, 127, 46, 47, 127, 47, 48, 127, 48, 49, 127, 49, 50, 127, 50, 51, 127, 51, 52, 127, 52, 53, 127, 53, 54, 127, 54, 55, 127, 55, 56, 127, 56, 57, 127, 57, 58, 127, 58, 59, 127, 59, 60, 127, 60, 61, 127, 61, 62, 127, 62, 63, 127, 63, 64, 127, 64, 65, 127, 65, 66, 127, 66, 67, 127, 67, 68, 127, 68, 69, 127, 69, 70, 127, 70, 71, 127, 71, 72, 127, 72, 73, 127, 73, 74, 127, 74, 75, 127, 75, 76, 127, 76, 77, 127, 77, 78, 127, 78, 79, 127, 79, 80, 127, 80, 81, 127, 81, 82, 127, 82, 83, 127, 83, 84, 127, 84, 85, 127, 85, 86, 127, 86, 87, 127, 87, 88, 127, 88, 89, 127, 89, 90, 127, 90, 91, 127, 91, 92, 127, 92, 93, 127, 93, 94, 127, 94, 95, 127, 95, 96, 127, 96, 97, 127, 97, 98, 127, 98, 99, 127, 99, 100, 127, 100, 101, 127, 101, 102, 127, 102, 103, 127, 103, 104, 127, 104, 105, 127, 105, 106, 127, 106, 107, 127, 107, 108, 127, 108, 109, 127, 109, 110, 127, 110, 111, 127, 111, 112, 127, 112, 113, 127, 113, 114, 127, 114, 115, 127, 115, 116, 127, 116, 117, 127, 117, 118, 127, 118, 119, 127, 119, 120, 127, 120, 121, 127, 121, 122, 127, 122, 123, 127, 123, 124, 124, 125, 126, 124, 126, 127, 128, 129, 130, 128, 130, 131, 139, 128, 131, 131, 132, 133, 139, 131, 133, 139, 133, 134, 134, 135, 136, 134, 136, 137, 139, 134, 137, 137, 138, 139];
fn paint_medal_svg(
    painter: &egui::Painter,
    center: Pos2,
    size: f32,
    color: Color32,
    verts: &[[f32; 2]],
    tris: &[u32],
) {
    let scale = size / 24.0;
    let ox = center.x - size * 0.5;
    let oy = center.y - size * 0.5;
    let mut mesh = egui::Mesh::default();
    mesh.vertices.reserve(verts.len());
    for &[x, y] in verts {
        mesh.colored_vertex(Pos2::new(ox + x * scale, oy + y * scale), color);
    }
    mesh.indices.extend_from_slice(tris);
    painter.add(mesh);
}

fn render_medal_card(
    ui: &mut Ui,
    state: &mut RewindUiState,
    clip: &ClipRecord,
    card_size: Vec2,
    grid: &MedalGridCtx<'_>,
    slot: MedalCardSlot,
) -> bool {
    let card_w = card_size.x;
    let thumb_h = card_size.y - 56.0;
    let (card_rect, card_resp) = ui.allocate_exact_size(card_size, Sense::click());
    if slot.mark_tour {
        ui.ctx()
            .data_mut(|d| d.insert_temp(Id::new("tour_first_clip_rect"), card_rect));
    }
    let ptr_over = ui
        .ctx()
        .pointer_interact_pos()
        .map(|p| card_rect.contains(p))
        .unwrap_or(false);
    let hovered = card_resp.hovered() || ptr_over;
    let hover_t = ui.ctx().animate_bool_with_time(
        Id::new(("medal_card_hov", slot.salt, clip.id)),
        hovered,
        0.14,
    );
    let thumb_rect = Rect::from_min_size(card_rect.left_top(), Vec2::new(card_w, thumb_h));
    let thumb_round = Rounding::same(10.0);
    if ptr_over {
        ui.ctx()
            .data_mut(|d| d.insert_temp(Id::new("medal_card_hover_seen"), true));
    }
    if ptr_over && state.card_hover_id != Some(clip.id) {
        state.card_hover_id = Some(clip.id);
        state.card_hover_since = grid.now_secs;
        state.clear_card_preview();
    }
    if !ptr_over && state.card_hover_id == Some(clip.id) {
        state.card_hover_id = None;
        state.clear_card_preview();
    }
    let preview_active = state.card_hover_id == Some(clip.id)
        && !grid.selection_active
        && (grid.now_secs - state.card_hover_since) >= 0.55;
    if state.card_hover_id == Some(clip.id) {
        if preview_active {
            if state.card_preview_path.as_deref() != Some(clip.file_path.as_str()) {
                let max_w = ((card_w * ui.ctx().pixels_per_point()) as u32).clamp(480, 960);
                state.card_preview = rewind::player::PreviewPlaybackDecoder::open(
                    std::path::Path::new(&clip.file_path),
                    max_w,
                    Some(ui.ctx().clone()),
                );
                state.card_preview_audio = if state.card_preview_muted {
                    None
                } else {
                    rewind::player::PreviewAudioPlayer::start(
                        std::path::Path::new(&clip.file_path),
                        clip.duration_secs,
                    )
                };
                state.card_preview_path = Some(clip.file_path.clone());
                state.card_preview_tex = None;
            }
            let mut got = None;
            if let Some(dec) = &state.card_preview {
                got = dec.take_latest();
            }
            if let Some((_seq, w, h, rgba)) = got {
                let sz = [w as usize, h as usize];
                let img = egui::ColorImage::from_rgba_unmultiplied(sz, &rgba);
                match state.card_preview_tex.as_mut() {
                    Some((p, tex)) if p == &clip.file_path && tex.size() == sz => {
                        tex.set(img, egui::TextureOptions::LINEAR);
                    }
                    _ => {
                        let tex = ui.ctx().load_texture(
                            format!("card_preview_{}", clip.id),
                            img,
                            egui::TextureOptions::LINEAR,
                        );
                        state.card_preview_tex = Some((clip.file_path.clone(), tex));
                    }
                }
            }
            ui.ctx().request_repaint();
        } else {
            ui.ctx().request_repaint();
        }
    }
    let preview_tex = if preview_active {
        state
            .card_preview_tex
            .as_ref()
            .filter(|(p, _)| p == &clip.file_path)
            .map(|(_, t)| t.clone())
    } else {
        None
    };
    let thumb_tex = match preview_tex {
        Some(t) => Some(t),
        None => state.get_or_load_thumbnail(ui.ctx(), &clip.thumb_path),
    };
    let thumb_fade = ui.ctx().animate_bool_with_time(
        Id::new(("medal_thumb_fade", clip.id)),
        thumb_tex.is_some(),
        0.18,
    );
    if let Some(tex) = thumb_tex {
        if thumb_fade < 0.99 {
            paint_empty_thumb_surface(ui.painter(), thumb_rect, thumb_round);
        }
        paint_rounded_image(
            ui.painter(),
            tex.id(),
            thumb_rect,
            thumb_round,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::from_rgba_unmultiplied(255, 255, 255, (255.0 * thumb_fade) as u8),
        );
    } else {
        paint_empty_thumb_surface(ui.painter(), thumb_rect, thumb_round);
    }
    let selected = state.clip_selected(clip.id);
    if selected {
        ui.painter().rect_filled(
            thumb_rect,
            thumb_round,
            Color32::from_rgba_unmultiplied(0, 0, 0, 90),
        );
    }
    let thumb_border = if selected {
        Color32::from_rgba_unmultiplied(255, 255, 255, 170)
    } else {
        lerp_color(
            Color32::from_rgba_unmultiplied(255, 255, 255, 15),
            Color32::from_rgba_unmultiplied(255, 255, 255, 41),
            hover_t,
        )
    };
    ui.painter().rect_stroke(
        thumb_rect,
        thumb_round,
        Stroke::new(1.0_f32, thumb_border),
    );

    let dur_str = clip.duration_str();
    let dur_font = medal_semibold(11.0);
    let dur_tw = ui
        .painter()
        .layout_no_wrap(
            dur_str.clone(),
            dur_font.clone(),
            Color32::WHITE,
        )
        .size()
        .x;
    let dur_w = dur_tw + 12.0;
    let dur_r = Rect::from_min_size(
        Pos2::new(
            thumb_rect.right() - dur_w - 8.0,
            thumb_rect.bottom() - 17.0 - 8.0,
        ),
        Vec2::new(dur_w, 17.0),
    );
    ui.painter().rect_filled(
        dur_r,
        Rounding::same(5.0),
        Color32::from_rgba_unmultiplied(0, 0, 0, (204.0 * (1.0 - hover_t)) as u8),
    );
    ui.painter().text(
        dur_r.center(),
        egui::Align2::CENTER_CENTER,
        dur_str,
        dur_font,
        Color32::from_rgba_unmultiplied(255, 255, 255, (255.0 * (1.0 - hover_t)) as u8),
    );

    let cb_center = Pos2::new(thumb_rect.left() + 20.0, thumb_rect.top() + 20.0);
    let cb_hit = Rect::from_center_size(cb_center, Vec2::splat(28.0));
    let cb_resp = ui.interact(
        cb_hit,
        Id::new(("medal_cb", slot.salt, clip.id)),
        Sense::click(),
    );
    let cb_hov_t = ui.ctx().animate_bool_with_time(
        Id::new(("medal_cb_hov", slot.salt, clip.id)),
        cb_resp.hovered(),
        0.14,
    );
    if selected || grid.selection_active || hovered || cb_resp.hovered() {
        let accent = ThemeAccent::from_config(&state.snapshot.config).color();
        if selected {
            ui.painter().circle_filled(cb_center, 11.0, accent);
            paint_icon(
                ui.painter(),
                Rect::from_center_size(cb_center, Vec2::splat(13.0)),
                UiIcon::Check,
                contrasting_fg(accent),
            );
        } else {
            let vis = if grid.selection_active {
                1.0
            } else {
                hover_t.max(cb_hov_t)
            };
            ui.painter().circle_stroke(
                cb_center,
                11.0,
                Stroke::new(1.7_f32, Color32::from_rgba_unmultiplied(229, 229, 229, (235.0 * vis) as u8)),
            );
        }
    }
    let cb_clicked = cb_resp.on_hover_cursor(CursorIcon::PointingHand).clicked();

    let star_center = Pos2::new(thumb_rect.right() - 20.0, thumb_rect.top() + 20.0);
    let star_box = Rect::from_center_size(star_center, Vec2::splat(40.0));
    let star_resp = ui.interact(
        star_box,
        Id::new(("medal_star", slot.salt, clip.id)),
        Sense::click(),
    );
    let star_hov_t = ui.ctx().animate_bool_with_time(
        Id::new(("medal_star_hov", slot.salt, clip.id)),
        star_resp.hovered(),
        0.14,
    );
    if clip.favorite || selected || hovered || star_resp.hovered() {
        let vis = if clip.favorite {
            1.0
        } else {
            hover_t.max(star_hov_t)
        };
        let alpha = (204.0 + 51.0 * star_hov_t).min(255.0) * vis;
        paint_icon_stroke(
            ui.painter(),
            Rect::from_center_size(star_center, Vec2::splat(24.0)),
            if clip.favorite {
                UiIcon::StarFilled
            } else {
                UiIcon::StarOutline
            },
            Color32::from_rgba_unmultiplied(255, 255, 255, alpha as u8),
            1.8,
        );
    }

    let mut mute_clicked = false;
    if hover_t > 0.01 {
        let mute_c = Pos2::new(thumb_rect.left() + 20.0, thumb_rect.bottom() - 20.0);
        let mute_hit = Rect::from_center_size(mute_c, Vec2::splat(36.0));
        let mute_resp = ui.interact(
            mute_hit,
            Id::new(("medal_mute", slot.salt, clip.id)),
            Sense::click(),
        );
        let mute_h = ui.ctx().animate_bool_with_time(
            Id::new(("medal_mute_h", slot.salt, clip.id)),
            mute_resp.hovered(),
            0.12,
        );
        let p = ui.painter();
        let fill_a = ((150.0 + 35.0 * mute_h) * hover_t) as u8;
        p.circle_filled(mute_c, 14.0, Color32::from_rgba_unmultiplied(10, 10, 12, fill_a));
        let glyph_col = Color32::from_rgba_unmultiplied(255, 255, 255, (255.0 * hover_t) as u8);
        if state.card_preview_muted {
            paint_medal_svg(
                p,
                mute_c,
                18.0,
                glyph_col,
                MEDAL_SVG_VOL_MUTED_VERTS,
                MEDAL_SVG_VOL_MUTED_TRIS,
            );
        } else {
            paint_medal_svg(
                p,
                mute_c,
                18.0,
                glyph_col,
                MEDAL_SVG_VOL_HIGH_VERTS,
                MEDAL_SVG_VOL_HIGH_TRIS,
            );
        }
        let mute_tip = if state.card_preview_muted {
            "Unmute"
        } else {
            "Mute"
        };
        mute_clicked = mute_resp
            .on_hover_text(mute_tip)
            .on_hover_cursor(CursorIcon::PointingHand)
            .clicked();
    }
    if mute_clicked {
        state.card_preview_muted = !state.card_preview_muted;
        if state.card_preview_muted {
            state.card_preview_audio = None;
        } else if preview_active
            && state.card_preview_audio.is_none()
            && state.card_preview_path.as_deref() == Some(clip.file_path.as_str())
        {
            state.card_preview_audio = rewind::player::PreviewAudioPlayer::start(
                std::path::Path::new(&clip.file_path),
                clip.duration_secs,
            );
        }
    }

    let footer_top = thumb_rect.bottom() + 10.0;
    let tile = Rect::from_min_size(
        Pos2::new(card_rect.left(), footer_top),
        Vec2::splat(38.0),
    );
    let accent = ThemeAccent::from_config(&state.snapshot.config).color();
    paint_medal_game_icon(ui, state, tile, &clip.game, accent, true);
    let text_x = tile.right() + 10.0;
    let text_w = (card_rect.right() - text_x).max(20.0);
    let display_title = format!(
        "{} - {}",
        clip.game,
        friendly_clip_title(&clip.title, &clip.game)
    );
    let title_font = medal_semibold(15.5);
    let title = fit_text_width(ui.painter(), &display_title, title_font.clone(), text_w);
    ui.painter().text(
        Pos2::new(text_x, footer_top + 10.0),
        egui::Align2::LEFT_CENTER,
        title,
        title_font,
        MEDAL_PRIMARY,
    );
    let meta = if clip.fps > 0 {
        format!(
            "{} • {} {}fps",
            clip.relative_time(grid.now_unix),
            clip.resolution_badge(),
            clip.fps
        )
    } else {
        format!(
            "{} • {}",
            clip.relative_time(grid.now_unix),
            clip.resolution_badge()
        )
    };
    let meta_font = FontId::proportional(12.5);
    let meta_fit = fit_text_width(ui.painter(), &meta, meta_font.clone(), text_w);
    ui.painter().text(
        Pos2::new(text_x, footer_top + 29.0),
        egui::Align2::LEFT_CENTER,
        meta_fit,
        meta_font,
        MEDAL_MUTED,
    );

    let ptr_pos = ui
        .ctx()
        .pointer_interact_pos()
        .unwrap_or(Pos2::new(-1.0, -1.0));
    if cb_clicked {
        apply_clip_click(
            state,
            grid.clips,
            slot.idx,
            grid.ctrl_held,
            grid.shift_held,
        );
        return true;
    }
    if star_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        state.dispatch_ipc(IpcRequest::ToggleFavorite { id: clip.id }, grid.now_secs);
        return true;
    }
    if mute_clicked {
        return true;
    }
    if card_resp.secondary_clicked() {
        if let Some(pos) = ui.ctx().pointer_interact_pos() {
            state.clip_context_menu = Some((clip.id, pos));
            ui.ctx()
                .data_mut(|d| d.insert_temp(Id::new("ctx_menu_opened_frame"), true));
        }
        return true;
    }
    if card_resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
        && !cb_hit.contains(ptr_pos)
        && !star_box.contains(ptr_pos)
    {
        if grid.ctrl_held || grid.shift_held {
            apply_clip_click(
                state,
                grid.clips,
                slot.idx,
                grid.ctrl_held,
                grid.shift_held,
            );
        } else {
            state.clear_clip_selection();
            state.clip_context_menu = None;
            ui.ctx()
                .data_mut(|d| d.insert_temp(Id::new("medal_modal_origin_rect"), thumb_rect));
            state.open_clip_modal_with_ctx(ui.ctx(), clip, grid.now_secs);
        }
        return true;
    }
    false
}

fn render_medal_clips_grid(
    ui: &mut Ui,
    state: &mut RewindUiState,
    clips: &[ClipRecord],
    grid: &MedalGridCtx<'_>,
    cfg: &MedalGridConfig,
) -> bool {
    if clips.is_empty() {
        return false;
    }
    let cols = cfg.cols.max(1);
    let card_w = ((ui.available_width() - 16.0 * (cols - 1) as f32) / cols as f32).max(160.0);
    let thumb_h = card_w * 9.0 / 16.0;
    let card_h = thumb_h + 56.0;
    let row_h = card_h + cfg.row_gap;
    let total_rows = clips.len().div_ceil(cols);
    let start_y = ui.cursor().top();
    let clip_r = ui.clip_rect();
    let (first_vis, end_vis) = if cfg.virtualize {
        (
            (((clip_r.top() - start_y) / row_h).floor().max(0.0) as usize).min(total_rows),
            (((clip_r.bottom() - start_y) / row_h).ceil().max(0.0) as usize).min(total_rows),
        )
    } else {
        (0, total_rows)
    };
    if first_vis > 0 {
        ui.add_space(first_vis as f32 * row_h);
    }
    let mut any_clicked = false;
    for (row_idx, row) in clips
        .chunks(cols)
        .enumerate()
        .skip(first_vis)
        .take(end_vis.saturating_sub(first_vis))
    {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            for (col_idx, clip) in row.iter().enumerate() {
                let slot = MedalCardSlot {
                    idx: row_idx * cols + col_idx,
                    salt: cfg.salt,
                    mark_tour: cfg.mark_tour && row_idx == 0 && col_idx == 0,
                };
                if render_medal_card(
                    ui,
                    state,
                    clip,
                    Vec2::new(card_w, card_h),
                    grid,
                    slot,
                ) {
                    any_clicked = true;
                }
            }
        });
        if cfg.row_gap > 0.0 {
            ui.add_space(cfg.row_gap);
        }
    }
    if end_vis < total_rows {
        ui.add_space((total_rows - end_vis) as f32 * row_h);
    }
    any_clicked
}

fn render_medal_library_sidebar(ui: &mut Ui, state: &mut RewindUiState) {
    let panel = ui.max_rect();
    ui.painter()
        .rect_filled(panel, Rounding::ZERO, Color32::from_rgb(0x12, 0x12, 0x14));
    ui.painter().line_segment(
        [
            Pos2::new(panel.right() - 0.5, panel.top()),
            Pos2::new(panel.right() - 0.5, panel.bottom()),
        ],
        Stroke::new(1.0_f32, Color32::from_rgb(0x1F, 0x1F, 0x21)),
    );
    ui.add_space(16.0);
    ui.horizontal(|ui| {
        ui.add_space(16.0);
        ui.label(
            RichText::new(tr_ui("Library"))
                .font(medal_semibold(16.0))
                .color(MEDAL_PRIMARY),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(12.0);
            let (btn_r, btn_resp) =
                ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
            btn_resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tr_ui("Toggle Sidebar"))
            });
            let hov = ui.ctx().animate_bool_with_time(
                Id::new("medal_lib_collapse_hov"),
                btn_resp.hovered(),
                0.12,
            );
            if hov > 0.01 {
                ui.painter().rect_filled(
                    btn_r,
                    Rounding::same(6.0),
                    Color32::from_rgba_unmultiplied(255, 255, 255, (22.0 * hov) as u8),
                );
            }
            let r = Rect::from_center_size(btn_r.center(), Vec2::splat(15.0));
            let p = ui.painter();
            p.rect_stroke(r, Rounding::same(3.0), Stroke::new(1.2_f32, MEDAL_MUTED));
            p.line_segment(
                [
                    Pos2::new(r.left() + 5.0, r.top() + 1.0),
                    Pos2::new(r.left() + 5.0, r.bottom() - 1.0),
                ],
                Stroke::new(1.2_f32, MEDAL_MUTED),
            );
        });
    });
    ui.add_space(12.0);
    let total = state.snapshot.clips.len();
    let favs = state.snapshot.clips.iter().filter(|c| c.favorite).count();
    let games = state.dynamic_games().len();
    let row = |ui: &mut Ui,
               label: &str,
               icon: UiIcon,
               count: Option<usize>,
               active: bool|
     -> bool {
        let (row_r, resp) = ui.allocate_exact_size(Vec2::new(236.0, 34.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
        let pill_r = Rect::from_min_max(
            Pos2::new(row_r.left() + 8.0, row_r.top() + 1.0),
            Pos2::new(row_r.right() - 8.0, row_r.bottom() - 1.0),
        );
        if active {
            ui.painter().rect_filled(
                pill_r,
                Rounding::same(6.0),
                Color32::from_rgb(0x2B, 0x2B, 0x2D),
            );
        } else {
            let hov = ui.ctx().animate_bool_with_time(
                Id::new(("medal_lib_row_hov", label)),
                resp.hovered(),
                0.12,
            );
            if hov > 0.01 {
                ui.painter().rect_filled(
                    pill_r,
                    Rounding::same(6.0),
                    Color32::from_rgba_unmultiplied(
                        255,
                        255,
                        255,
                        (14.0 * hov) as u8,
                    ),
                );
            }
        }
        let icon_r = Rect::from_center_size(
            Pos2::new(row_r.left() + 26.0, row_r.center().y),
            Vec2::splat(15.0),
        );
        paint_icon_stroke(
            ui.painter(),
            icon_r,
            icon,
            if active { MEDAL_PRIMARY } else { MEDAL_RAIL_INACTIVE },
            1.6,
        );
        ui.painter().text(
            Pos2::new(row_r.left() + 44.0, row_r.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            if active {
                medal_semibold(13.5)
            } else {
                FontId::proportional(13.5)
            },
            if active {
                MEDAL_PRIMARY
            } else {
                MEDAL_TOP_SECONDARY
            },
        );
        if let Some(n) = count {
            ui.painter().text(
                Pos2::new(row_r.right() - 34.0, row_r.center().y),
                egui::Align2::RIGHT_CENTER,
                n.to_string(),
                FontId::proportional(12.0),
                MEDAL_DIM,
            );
        }
        resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
    };
    if row(
        ui,
        tr_ui("All Clips"),
        UiIcon::Grid,
        Some(total),
        state.active_tab == NavTab::AllClips,
    ) {
        state.filter_pill = FilterPill::AllClips;
        state.navigate(NavTab::AllClips);
    }
    ui.add_space(16.0);
    ui.horizontal(|ui| {
        ui.add_space(16.0);
        ui.label(
            RichText::new(tr_ui("COLLECTIONS"))
                .size(10.5)
                .strong()
                .color(MEDAL_DIM),
        );
    });
    ui.add_space(4.0);
    if row(
        ui,
        tr_ui("Favorites"),
        UiIcon::StarOutline,
        Some(favs),
        state.active_tab == NavTab::Favorites,
    ) {
        state.filter_pill = FilterPill::Favorites;
        state.navigate(NavTab::Favorites);
    }
    ui.add_space(16.0);
    ui.horizontal(|ui| {
        ui.add_space(16.0);
        ui.label(
            RichText::new(tr_ui("MORE"))
                .size(10.5)
                .strong()
                .color(MEDAL_DIM),
        );
    });
    ui.add_space(4.0);
    if row(
        ui,
        tr_ui("Folders"),
        UiIcon::Folder,
        Some(games),
        false,
    ) {
        state.navigate(NavTab::Folders);
    }
}

fn render_medal_library(
    ui: &mut Ui,
    state: &mut RewindUiState,
    now_secs: f64,
    scroll_id: &str,
) {
    let now_unix = rewind::win_ffi::unix_now_secs();
    let clips: Vec<ClipRecord> = state.filtered_clips().into_iter().cloned().collect();
    let heading = if state.active_tab == NavTab::Favorites {
        tr_ui("Favorites")
    } else if state.active_tab == NavTab::Home {
        tr_ui("Clips & Highlights")
    } else {
        ""
    };
    let show_heading = !heading.is_empty();
    smooth_bounce_scroll(ui, scroll_id, |ui| {
        if show_heading {
            ui.label(
                RichText::new(heading)
                    .font(medal_semibold(24.0))
                    .color(MEDAL_PRIMARY),
            );
            ui.add_space(12.0);
        }
        if state.snapshot.clips.is_empty() {
            if state.snapshot_loaded {
                ui.add_space(20.0);
                render_empty_library_state(ui, state, now_secs);
            }
            return;
        }
        ui.add_space(11.0);
        render_medal_filter_strip(ui, state);
        ui.add_space(25.0);

        let (ctrl_held, shift_held) = ui
            .ctx()
            .input(|i| (i.modifiers.command, i.modifiers.shift));
        if state.selected_clip_id.is_none()
            && state.rename_modal_clip.is_none()
            && !state.show_close_recording_notice
            && state.clip_context_menu.is_none()
            && !ui.ctx().wants_keyboard_input()
        {
            let (esc, ctrl_a) = ui.ctx().input(|i| {
                (
                    i.key_pressed(Key::Escape),
                    i.key_pressed(Key::A) && i.modifiers.command,
                )
            });
            if esc && (!state.selected_clips.is_empty() || state.bulk_delete_confirm) {
                state.clear_clip_selection();
            } else if ctrl_a {
                state.bulk_delete_confirm = false;
                state.selected_clips.clear();
                state.selected_clips.extend(clips.iter().map(|c| c.id));
                state.clip_select_anchor = Some(0);
            }
        }
        let selection_active = !state.selected_clips.is_empty();
        let mut any_card_clicked = false;

        let show_favorites = medal_show_favorites_section(
            &state.filter_pill,
            state.active_tab,
            &clips,
        );
        if show_favorites {
            let favorites: Vec<ClipRecord> = clips
                .iter()
                .filter(|c| c.favorite)
                .cloned()
                .collect();
            let fav_total = favorites.len();
            let page_count = fav_total.div_ceil(3).max(1);
            let page_id = Id::new("medal_fav_page");
            let mut page = ui
                .ctx()
                .data(|d| d.get_temp::<usize>(page_id).unwrap_or(0));
            if page >= page_count {
                page = page_count - 1;
            }
            let (head_rect, _) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), 22.0),
                Sense::hover(),
            );
            ui.painter().text(
                Pos2::new(head_rect.left(), head_rect.center().y),
                egui::Align2::LEFT_CENTER,
                tr_ui("Favorites"),
                medal_semibold(19.5),
                MEDAL_PRIMARY,
            );
            let next_r = Rect::from_min_size(
                Pos2::new(head_rect.right() - 22.0, head_rect.center().y - 11.0),
                Vec2::splat(22.0),
            );
            let prev_r = Rect::from_min_size(
                Pos2::new(head_rect.right() - 52.0, head_rect.center().y - 11.0),
                Vec2::splat(22.0),
            );
            let prev_resp = ui.interact(prev_r, Id::new("medal_fav_prev"), Sense::click());
            let next_resp = ui.interact(next_r, Id::new("medal_fav_next"), Sense::click());
            let prev_enabled = page > 0;
            let next_enabled = page + 1 < page_count;
            paint_icon(
                ui.painter(),
                prev_r.shrink(3.0),
                UiIcon::ChevronLeft,
                if prev_enabled && prev_resp.hovered() {
                    MEDAL_PRIMARY
                } else if prev_enabled {
                    MEDAL_TOP_SECONDARY
                } else {
                    MEDAL_DIM
                },
            );
            paint_icon(
                ui.painter(),
                next_r.shrink(3.0),
                UiIcon::ChevronRight,
                if next_enabled && next_resp.hovered() {
                    MEDAL_PRIMARY
                } else if next_enabled {
                    MEDAL_TOP_SECONDARY
                } else {
                    MEDAL_DIM
                },
            );
            if prev_enabled
                && prev_resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
            {
                page -= 1;
            }
            if next_enabled
                && next_resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
            {
                page += 1;
            }
            ui.ctx().data_mut(|d| d.insert_temp(page_id, page));
            ui.add_space(12.0);
            let start = page * 3;
            let end = (start + 3).min(fav_total);
            let page_clips: Vec<ClipRecord> = favorites[start..end].to_vec();
            let fav_grid = MedalGridCtx {
                clips: &page_clips,
                now_unix,
                now_secs,
                selection_active,
                ctrl_held,
                shift_held,
            };
            let fav_cfg = MedalGridConfig {
                salt: "fav",
                row_gap: 0.0,
                mark_tour: false,
                virtualize: false,
                cols: 3,
            };
            if render_medal_clips_grid(ui, state, &page_clips, &fav_grid, &fav_cfg) {
                any_card_clicked = true;
            }
            ui.add_space(34.0);
        }

        ui.label(
            RichText::new(tr_ui("Recent Captures"))
                .font(medal_semibold(19.5))
                .color(MEDAL_PRIMARY),
        );
        ui.add_space(12.0);
        if clips.is_empty() {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(tr_ui("No clips match your current filter"))
                        .size(15.0)
                        .color(MEDAL_MUTED),
                );
            });
        } else {
            let grid = MedalGridCtx {
                clips: &clips,
                now_unix,
                now_secs,
                selection_active,
                ctrl_held,
                shift_held,
            };
            let cfg = MedalGridConfig {
                salt: "recent",
                row_gap: 24.0,
                mark_tour: true,
                virtualize: true,
                cols: 4,
            };
            if render_medal_clips_grid(ui, state, &clips, &grid, &cfg) {
                any_card_clicked = true;
            }
            clear_selection_on_empty_space(
                ui,
                state,
                selection_active,
                any_card_clicked,
            );
        }
    });
}

fn render_home(
    ui: &mut Ui,
    state: &mut RewindUiState,
    pop: &mut PopoverLayout,
    now_secs: f64,
) {
    if is_medal_theme() {
        render_medal_library(ui, state, now_secs, "home_scroll");
        return;
    }
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let medal = is_medal_theme();
    let games = state.dynamic_games();

    smooth_bounce_scroll(ui, "home_scroll", |ui| {
            if medal {
                ui.label(
                    RichText::new(tr_ui("Clips & Highlights"))
                        .size(26.0)
                        .strong()
                        .color(text_primary()),
                );
                ui.add_space(14.0);
            }
            if state.snapshot.clips.is_empty() {
                if state.snapshot_loaded {
                    render_empty_library_state(ui, state, now_secs);
                }
                return;
            }

            if !games.is_empty() && !medal {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(rewind::i18n::tr(state.snapshot.config.language, "Your Games"))
                            .font(ui_semibold(16.0))
                            .color(text_primary()),
                    );
                    ui.add_space(6.0);
                    let (info_rect, info_resp) =
                        ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    let info_col = if info_resp.hovered() {
                        text_primary()
                    } else {
                        text_muted()
                    };
                    ui.painter().circle_stroke(
                        info_rect.center(),
                        7.0,
                        Stroke::new(1.1_f32, info_col),
                    );
                    ui.painter().text(
                        info_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "i",
                        FontId::proportional(11.0),
                        info_col,
                    );
                    info_resp.on_hover_text(tr_ui(
                        "Click the pen icon or right-click a card to customize covers.\nRecommended: 16:9 (e.g. 640×360 or 1280×720) • PNG, JPG, WebP, BMP, GIF.\nOther sizes like 400×400 are center-cropped cleanly.",
                    ));
                });
                ui.add_space(12.0);

                let avail_w = ui.available_width();
                let gap = 14.0;
                let card_w = ((avail_w - gap * 3.0) / 4.0).max(160.0);
                let banner_h = card_w * 9.0 / 16.0;
                let card_h = banner_h + 52.0;

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for game in games.iter().take(4) {
                        ui.push_id(&game.name, |ui| {
                        let (slot_rect, resp) =
                            ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click());
                        let cover_btn_rect = Rect::from_min_size(
                            Pos2::new(slot_rect.left() + 8.0, slot_rect.top() + 8.0),
                            Vec2::splat(22.0),
                        );
                        let cover_btn_resp = ui.interact(
                            cover_btn_rect,
                            ui.id().with(("game_cover_btn", &game.name)),
                            Sense::click(),
                        );
                        let hovered = resp.hovered() || cover_btn_resp.hovered();
                        let active_game =
                            state.filter_pill == FilterPill::Game(game.name.clone());

                        let banner_rect = Rect::from_min_max(
                            slot_rect.left_top(),
                            Pos2::new(slot_rect.right(), slot_rect.top() + banner_h),
                        );
                        let cover_hidden = state
                            .snapshot
                            .config
                            .hidden_game_covers
                            .iter()
                            .any(|g| g.eq_ignore_ascii_case(&game.name));
                        let custom_cover = state
                            .snapshot
                            .config
                            .custom_game_covers
                            .get(&game.name)
                            .filter(|p| {
                                !p.trim().is_empty() && std::path::Path::new(p.as_str()).exists()
                            })
                            .cloned();
                        let thumb_tex = if cover_hidden {
                            state.get_or_load_thumbnail(ui.ctx(), &game.latest_thumb_path)
                        } else if let Some(path) = custom_cover.as_deref() {
                            state.get_or_load_thumbnail(ui.ctx(), path)
                        } else {
                            state
                                .get_or_fetch_game_cover(ui.ctx(), &game.name)
                                .or_else(|| {
                                    state.get_or_load_thumbnail(ui.ctx(), &game.latest_thumb_path)
                                })
                        };
                        let top_round = Rounding {
                            nw: 10.0,
                            ne: 10.0,
                            sw: 0.0,
                            se: 0.0,
                        };
                        if let Some(tex) = thumb_tex {
                            let ts = tex.size_vec2();
                            let uv = if ts.x > 0.0 && ts.y > 0.0 && banner_rect.height() > 0.0 {
                                let src_aspect = ts.x / ts.y;
                                let dst_aspect = banner_rect.width() / banner_rect.height();
                                if (src_aspect - dst_aspect).abs() < 0.01 {
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))
                                } else if src_aspect > dst_aspect {
                                    let w = dst_aspect / src_aspect;
                                    let pad = (1.0 - w) * 0.5;
                                    Rect::from_min_max(Pos2::new(pad, 0.0), Pos2::new(1.0 - pad, 1.0))
                                } else {
                                    let h = src_aspect / dst_aspect;
                                    let pad = (1.0 - h) * 0.5;
                                    Rect::from_min_max(Pos2::new(0.0, pad), Pos2::new(1.0, 1.0 - pad))
                                }
                            } else {
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))
                            };
                            paint_rounded_image(
                                ui.painter(),
                                tex.id(),
                                banner_rect,
                                top_round,
                                uv,
                                Color32::WHITE,
                            );
                        } else {
                            paint_empty_thumb_surface(ui.painter(), banner_rect, top_round);
                        }

                        let footer_rect = Rect::from_min_max(
                            Pos2::new(slot_rect.left(), slot_rect.top() + banner_h),
                            slot_rect.right_bottom(),
                        );
                        ui.painter().rect_filled(
                            footer_rect,
                            Rounding {
                                nw: 0.0,
                                ne: 0.0,
                                sw: 10.0,
                                se: 10.0,
                            },
                            if hovered { card_hover() } else { card_bg() },
                        );

                        let border_col = if active_game {
                            accent.color()
                        } else if hovered {
                            border_bright()
                        } else {
                            border_col()
                        };
                        ui.painter().rect_stroke(
                            slot_rect,
                            Rounding::same(10.0),
                            Stroke::new(1.0_f32, border_col),
                        );

                        let badge_c = Pos2::new(slot_rect.right() - 17.0, slot_rect.top() + 16.0);
                        ui.painter().circle_filled(
                            badge_c,
                            10.0,
                            Color32::from_rgba_unmultiplied(10, 10, 12, 220),
                        );
                        ui.painter().circle_stroke(
                            badge_c,
                            10.0,
                            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 32)),
                        );
                        ui.painter().text(
                            badge_c,
                            egui::Align2::CENTER_CENTER,
                            game.clip_count.to_string(),
                            ui_semibold(10.5),
                            text_primary(),
                        );

                        let icon_rect = Rect::from_min_size(
                            Pos2::new(footer_rect.left() + 12.0, footer_rect.center().y - 11.0),
                            Vec2::splat(22.0),
                        );
                        paint_game_badge(ui, state, icon_rect, &game.name, accent.color());
                        ui.painter().text(
                            Pos2::new(icon_rect.right() + 10.0, footer_rect.top() + 16.0),
                            egui::Align2::LEFT_CENTER,
                            truncate_text(&game.name, 16),
                            ui_semibold(13.5),
                            text_primary(),
                        );
                        let sub = format!(
                            "{} {}  •  {}",
                            game.clip_count,
                            tr_ui(if game.clip_count == 1 { "clip" } else { "clips" }),
                            RewindUiState::format_relative_unix(game.latest_unix)
                        );
                        let sub_fit = fit_text_width(
                            ui.painter(),
                            &sub,
                            FontId::proportional(11.0),
                            (footer_rect.right() - icon_rect.right() - 18.0).max(40.0),
                        );
                        ui.painter().text(
                            Pos2::new(icon_rect.right() + 10.0, footer_rect.top() + 33.0),
                            egui::Align2::LEFT_CENTER,
                            sub_fit,
                            FontId::proportional(11.0),
                            text_muted(),
                        );

                        let show_cover_btn = hovered;
                        if show_cover_btn {
                            let pill_bg = if cover_btn_resp.hovered() {
                                Color32::from_rgba_unmultiplied(28, 28, 30, 240)
                            } else {
                                Color32::from_rgba_unmultiplied(12, 12, 14, 210)
                            };
                            ui.painter()
                                .circle_filled(cover_btn_rect.center(), 11.0, pill_bg);
                            ui.painter().circle_stroke(
                                cover_btn_rect.center(),
                                11.0,
                                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 35)),
                            );
                            paint_icon(
                                ui.painter(),
                                cover_btn_rect.shrink(5.0),
                                UiIcon::Edit,
                                text_primary(),
                            );
                        }
                        let mut cover_changed = false;
                        if cover_btn_resp
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(tr_ui("Upload custom cover (16:9 recommended, e.g. 640×360)"))
                            .clicked()
                        {
                            if let Some(chosen) = pick_image_file_dialog() {
                                state.thumb_cache.remove(&chosen);
                                state
                                    .snapshot
                                    .config
                                    .custom_game_covers
                                    .insert(game.name.clone(), chosen);
                                state
                                    .snapshot
                                    .config
                                    .hidden_game_covers
                                    .retain(|g| !g.eq_ignore_ascii_case(&game.name));
                                cover_changed = true;
                            }
                        }

                        resp.context_menu(|ui| {
                            ui.set_min_width(210.0);
                            if ui.button(tr_ui("Set Custom Cover...")).clicked() {
                                if let Some(chosen) = pick_image_file_dialog() {
                                    state.thumb_cache.remove(&chosen);
                                    state
                                        .snapshot
                                        .config
                                        .custom_game_covers
                                        .insert(game.name.clone(), chosen);
                                    state
                                        .snapshot
                                        .config
                                        .hidden_game_covers
                                        .retain(|g| !g.eq_ignore_ascii_case(&game.name));
                                    cover_changed = true;
                                }
                                ui.close_menu();
                            }
                            if !state.snapshot.config.steamgriddb_api_key.trim().is_empty() {
                                if ui.button(tr_ui("Refresh SteamGridDB Cover")).clicked() {
                                    let cache_file =
                                        rewind::game_icons::cover_cache_path_for_game(&game.name);
                                    let _ = std::fs::remove_file(cache_file);
                                    state.game_cover_cache.remove(&game.name);
                                    state
                                        .snapshot
                                        .config
                                        .hidden_game_covers
                                        .retain(|g| !g.eq_ignore_ascii_case(&game.name));
                                    state
                                        .snapshot
                                        .config
                                        .custom_game_covers
                                        .remove(&game.name);
                                    cover_changed = true;
                                    ui.close_menu();
                                }
                            } else if ui.button(tr_ui("Use SteamGridDB Covers...")).clicked() {
                                state.navigate(NavTab::Settings);
                                state.settings_category = SettingsCategory::Personalization;
                                ui.close_menu();
                            }
                            if !cover_hidden {
                                if ui.button(tr_ui("Remove Cover (Use Latest Clip)")).clicked() {
                                    state
                                        .snapshot
                                        .config
                                        .custom_game_covers
                                        .remove(&game.name);
                                    state
                                        .snapshot
                                        .config
                                        .hidden_game_covers
                                        .push(game.name.clone());
                                    cover_changed = true;
                                    ui.close_menu();
                                }
                            } else if !state.snapshot.config.steamgriddb_api_key.trim().is_empty()
                                && ui.button(tr_ui("Restore SteamGridDB Cover")).clicked()
                            {
                                state
                                    .snapshot
                                    .config
                                    .hidden_game_covers
                                    .retain(|g| !g.eq_ignore_ascii_case(&game.name));
                                cover_changed = true;
                                ui.close_menu();
                            }
                            ui.separator();
                            ui.label(
                                RichText::new(tr_ui("Recommended: 16:9 (640×360 or 1280×720)"))
                                    .size(11.0)
                                    .color(text_muted()),
                            );
                            ui.label(
                                RichText::new(tr_ui("Supports PNG, JPG, WebP, BMP, GIF"))
                                    .size(11.0)
                                    .color(text_muted()),
                            );
                        });

                        if cover_changed {
                            state.dispatch_ipc(
                                IpcRequest::UpdateConfig(state.snapshot.config.clone()),
                                now_secs,
                            );
                        }

                        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
                            && !cover_changed
                        {
                            if state.filter_pill == FilterPill::Game(game.name.clone()) {
                                state.filter_pill = FilterPill::AllClips;
                            } else {
                                state.filter_pill = FilterPill::Game(game.name.clone());
                            }
                        }
                        });
                    }
                });

                ui.add_space(18.0);
            }

            render_filter_bar(ui, state, pop);
            ui.add_space(16.0);
            let home_clips: Vec<ClipRecord> = state.filtered_clips().into_iter().cloned().collect();
            render_clips_collection(ui, state, &home_clips, now_secs);
        });
}

fn render_empty_library_state(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64) {
    if !state.snapshot_loaded {
        return;
    }
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let hk = rewind::win_ffi::hotkey_display_label(&state.snapshot.config.hotkey_save_clip);

    egui::Frame::none()
        .fill(card_bg())
        .stroke(Stroke::new(1.0_f32, border_col()))
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::symmetric(14.0, 10.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                paint_icon(ui.painter(), ic_r, UiIcon::Library, accent.color());
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.set_max_width((ui.available_width() - 148.0).max(180.0));
                    let clip_len_lbl = state.snapshot.config.clip_length.short_label();
                    ui.label(
                        RichText::new(tr_ui("Ready to clip!"))
                            .size(13.5)
                            .strong()
                            .color(text_primary()),
                    );
                    ui.label(
                        RichText::new(format!(
                            "1. {}   •   2. {} {hk} ({clip_len_lbl})   •   3. {}",
                            tr_ui("Open any game"),
                            tr_ui("Press"),
                            tr_ui("Click a clip to trim or share to Discord"),
                        ))
                        .size(11.5)
                        .color(text_muted()),
                    );
                });
                let pending_test_clip_at =
                    ui.ctx().data(|d| d.get_temp::<f64>(Id::new("test_clip_pending_at")));
                if let Some(fire_at) = pending_test_clip_at {
                    if now_secs >= fire_at {
                        ui.ctx()
                            .data_mut(|d| d.remove::<f64>(Id::new("test_clip_pending_at")));
                        state.dispatch_ipc(IpcRequest::SaveClipNow, now_secs);
                    } else {
                        ui.ctx().request_repaint();
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let is_pending = pending_test_clip_at.is_some();
                    let cta_label = tr_ui(if is_pending {
                        "Capturing Desktop..."
                    } else {
                        "Save Test Clip"
                    });
                    let cta_w = (ui
                        .painter()
                        .layout_no_wrap(cta_label.to_owned(), FontId::proportional(12.5), Color32::WHITE)
                        .size()
                        .x
                        + 28.0)
                        .max(124.0);
                    let (btn_r, btn_resp) =
                        ui.allocate_exact_size(Vec2::new(cta_w, 28.0), Sense::click());
                    btn_resp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, cta_label)
                    });
                    ui.painter().rect_filled(
                        btn_r,
                        Rounding::same(8.0),
                        if btn_resp.hovered() {
                            accent.color()
                        } else {
                            accent.soft_bg()
                        },
                    );
                    ui.painter().rect_stroke(
                        btn_r,
                        Rounding::same(8.0),
                        Stroke::new(1.0_f32, accent.color()),
                    );
                    ui.painter().text(
                        btn_r.center(),
                        egui::Align2::CENTER_CENTER,
                        cta_label,
                        FontId::proportional(12.5),
                        if btn_resp.hovered() {
                            contrasting_fg(accent.color())
                        } else {
                            text_primary()
                        },
                    );
                    if !is_pending
                        && btn_resp
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(tr_ui("Saves a quick clip right now so you can test video and audio"))
                            .clicked()
                    {
                        if state.snapshot.active_game.is_none()
                            && state.snapshot.manual_source.is_none()
                        {
                            state.dispatch_ipc(
                                IpcRequest::SetCaptureSource(Some("Desktop".to_owned())),
                                now_secs,
                            );
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(Id::new("test_clip_pending_at"), now_secs + 1.5);
                            });
                            state.status_banner = Some((tr_ui("Capturing Desktop...").to_owned(), now_secs));
                        } else {
                            state.dispatch_ipc(IpcRequest::SaveClipNow, now_secs);
                        }
                    }
                });
            });
        });
}

fn render_library(
    ui: &mut Ui,
    state: &mut RewindUiState,
    pop: &mut PopoverLayout,
    now_secs: f64,
) {
    if is_medal_theme() {
        let full_h = ui.available_height();
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(
                Vec2::new(236.0, full_h),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(236.0);
                    ui.set_min_height(full_h);
                    render_medal_library_sidebar(ui, state);
                },
            );
            let right_w = ui.available_width().max(320.0);
            ui.allocate_ui_with_layout(
                Vec2::new(right_w, full_h),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(right_w);
                    egui::Frame::none()
                        .inner_margin(Margin {
                            left: 22.0,
                            right: 20.0,
                            top: 22.0,
                            bottom: 18.0,
                        })
                        .show(ui, |ui| {
                            ui.set_width((right_w - 42.0).max(200.0));
                            render_medal_library(ui, state, now_secs, "library_scroll");
                        });
                },
            );
        });
        return;
    }
    smooth_bounce_scroll(ui, "library_scroll", |ui| {
            let heading = rewind::i18n::tr(
                state.snapshot.config.language,
                if state.active_tab == NavTab::Favorites {
                    "Favorites"
                } else {
                    "All Clips"
                },
            );
            let clips: Vec<ClipRecord> = state.filtered_clips().into_iter().cloned().collect();
            let visible_count = clips.len();
            let medal = is_medal_theme();
            ui.label(
                RichText::new(heading)
                    .font(if medal { medal_semibold(24.0) } else { ui_semibold(21.0) })
                    .color(text_primary()),
            );
            ui.add_space(2.0);
            if state.snapshot_loaded {
                let sub = format!(
                    "{} {}  •  {:.2} GB {}",
                    visible_count,
                    tr_ui(if visible_count == 1 { "clip" } else { "clips" }),
                    state.used_storage_gb(),
                    tr_ui("stored")
                );
                ui.label(RichText::new(sub).size(12.0).color(text_muted()));
            }
            ui.add_space(14.0);

            if state.snapshot.clips.is_empty() {
                if state.snapshot_loaded {
                    render_empty_library_state(ui, state, now_secs);
                }
                return;
            }

            render_filter_bar(ui, state, pop);
            ui.add_space(16.0);
            render_clips_collection(ui, state, &clips, now_secs);
        });
}

fn render_folders(ui: &mut Ui, state: &mut RewindUiState) {
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let games = state.dynamic_games();
    let root_folder = state.snapshot.config.clips_folder.clone();

    smooth_bounce_scroll(ui, "folders_scroll", |ui| {
            ui.label(RichText::new(tr_ui("Game Folders")).font(ui_semibold(21.0)).color(text_primary()));
            ui.add_space(2.0);
            ui.label(
                RichText::new(format!("{} {root_folder}", tr_ui("Storage Root:")))
                    .size(12.0)
                    .color(text_muted()),
            );
            ui.add_space(16.0);

            if games.is_empty() {
                ui.label(
                    RichText::new(tr_ui(
                        "No game folders yet. Saved clips are organized automatically by game.",
                    ))
                    .size(13.0)
                    .color(text_muted()),
                );
                return;
            }

            let gap = 14.0;
            let cols = 4;
            let card_w =
                ((ui.available_width() - gap * (cols - 1) as f32) / cols as f32).max(160.0);

            for chunk in games.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for game in chunk {
                        let (rect, resp) =
                            ui.allocate_exact_size(Vec2::new(card_w, 118.0), Sense::click());
                        ui.painter().rect_filled(
                            rect,
                            Rounding::same(10.0),
                            if resp.hovered() { card_hover() } else { card_bg() },
                        );
                        ui.painter().rect_stroke(
                            rect,
                            Rounding::same(10.0),
                            Stroke::new(
                                1.0_f32,
                                if resp.hovered() { border_bright() } else { border_col() },
                            ),
                        );

                        let icon_r = Rect::from_min_size(
                            Pos2::new(rect.left() + 14.0, rect.top() + 16.0),
                            Vec2::splat(26.0),
                        );
                        paint_game_badge(ui, state, icon_r, &game.name, accent.color());

                        ui.painter().text(
                            Pos2::new(icon_r.right() + 10.0, icon_r.center().y),
                            egui::Align2::LEFT_CENTER,
                            truncate_text(&game.name, 16),
                            ui_semibold(14.5),
                            text_primary(),
                        );
                        ui.painter().text(
                            Pos2::new(rect.left() + 14.0, rect.top() + 62.0),
                            egui::Align2::LEFT_CENTER,
                            truncate_text(&format!("{root_folder}\\{}", game.name), 30),
                            FontId::proportional(11.0),
                            text_dim(),
                        );
                        ui.painter().text(
                            Pos2::new(rect.left() + 14.0, rect.top() + 88.0),
                            egui::Align2::LEFT_CENTER,
                            format!(
                                "{} {}  •  {:.2} GB",
                                game.clip_count,
                                tr_ui(if game.clip_count == 1 { "clip" } else { "clips" }),
                                game.total_bytes as f32 / (1024.0 * 1024.0 * 1024.0)
                            ),
                            FontId::proportional(12.0),
                            text_muted(),
                        );

                        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            state.filter_pill = FilterPill::Game(game.name.clone());
                            state.navigate(NavTab::AllClips);
                        }
                    }
                });
                ui.add_space(12.0);
            }
        });
}

fn render_filter_bar(ui: &mut Ui, state: &mut RewindUiState, pop: &mut PopoverLayout) {
    if is_medal_theme() {
        render_filter_bar_medal(ui, state);
        return;
    }
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let games = state.dynamic_games();

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0;

        let mut pills: Vec<(FilterPill, String, bool, bool)> = vec![
            (FilterPill::AllClips, tr_ui("All Clips").to_owned(), false, false),
            (FilterPill::Favorites, tr_ui("Favorites").to_owned(), true, false),
        ];
        if state.active_tab != NavTab::Home || games.is_empty() {
            for g in games.iter().take(6) {
                pills.push((FilterPill::Game(g.name.clone()), g.name.clone(), false, true));
            }
        } else if let FilterPill::Game(ref active_game) = state.filter_pill {
            pills.push((
                FilterPill::Game(active_game.clone()),
                active_game.clone(),
                false,
                true,
            ));
        }

        for (pill, label, is_star, is_game) in pills {
            let active = state.filter_pill == pill;
            let disp_label = truncate_text(&label, 14);
            let text_w = ui
                .painter()
                .layout_no_wrap(disp_label, FontId::proportional(12.0), text_primary())
                .size()
                .x;
            let extra = if is_game {
                17.0
            } else if is_star {
                14.0
            } else {
                0.0
            };
            let w = (text_w + extra + 24.0).min(156.0);

            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &label));
            let bg = if active {
                Color32::from_rgb(244, 244, 246)
            } else if resp.hovered() {
                card_hover()
            } else {
                pill_bg()
            };
            ui.painter().rect_filled(rect, Rounding::same(8.0), bg);
            if !active {
                ui.painter().rect_stroke(
                    rect,
                    Rounding::same(8.0),
                    Stroke::new(1.0_f32, if resp.hovered() { border_bright() } else { border_col() }),
                );
            }

            let mut text_x = rect.left() + 12.0;
            if is_star {
                let s_rect = Rect::from_center_size(
                    Pos2::new(rect.left() + 16.0, rect.center().y),
                    Vec2::splat(11.0),
                );
                paint_icon(ui.painter(), s_rect, UiIcon::StarFilled, STAR_GOLD);
                text_x = rect.left() + 26.0;
            } else if is_game {
                let g_rect = Rect::from_center_size(
                    Pos2::new(rect.left() + 16.0, rect.center().y),
                    Vec2::splat(17.0),
                );
                paint_game_badge(ui, state, g_rect, &label, accent.color());
                text_x = rect.left() + 29.0;
            }

            let text_col = if active {
                Color32::from_rgb(11, 11, 14)
            } else if resp.hovered() {
                text_primary()
            } else {
                text_muted()
            };
            ui.painter().text(
                Pos2::new(text_x, rect.center().y),
                egui::Align2::LEFT_CENTER,
                truncate_text(&label, 14),
                if active { ui_semibold(12.0) } else { FontId::proportional(12.0) },
                text_col,
            );

            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                state.filter_pill = pill;
            }
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;

            let (seg_rect, _) = ui.allocate_exact_size(Vec2::new(60.0, 28.0), Sense::hover());
            ui.painter().rect_filled(seg_rect, Rounding::same(8.0), pill_bg());
            ui.painter()
                .rect_stroke(seg_rect, Rounding::same(8.0), Stroke::new(1.0_f32, border_col()));

            let grid_r = Rect::from_min_max(
                seg_rect.left_top() + Vec2::splat(2.0),
                Pos2::new(seg_rect.center().x - 1.0, seg_rect.bottom() - 2.0),
            );
            let list_r = Rect::from_min_max(
                Pos2::new(seg_rect.center().x + 1.0, seg_rect.top() + 2.0),
                seg_rect.right_bottom() - Vec2::splat(2.0),
            );

            let grid_resp = ui.interact(grid_r, Id::new("view_grid_btn"), Sense::click());
            let list_resp = ui.interact(list_r, Id::new("view_list_btn"), Sense::click());

            if state.view_mode == ViewMode::Grid {
                ui.painter()
                    .rect_filled(grid_r, Rounding::same(6.0), icon_box_bg());
            }
            if state.view_mode == ViewMode::List {
                ui.painter()
                    .rect_filled(list_r, Rounding::same(6.0), icon_box_bg());
            }

            paint_icon(
                ui.painter(),
                grid_r.shrink(5.5),
                UiIcon::Grid,
                if state.view_mode == ViewMode::Grid {
                    text_primary()
                } else {
                    text_dim()
                },
            );
            paint_icon(
                ui.painter(),
                list_r.shrink(5.5),
                UiIcon::List,
                if state.view_mode == ViewMode::List {
                    text_primary()
                } else {
                    text_dim()
                },
            );

            if grid_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                state.view_mode = ViewMode::Grid;
            }
            if list_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                state.view_mode = ViewMode::List;
            }

            let sort_resp = dropdown_pill(
                ui,
                state.sort_order.label(),
                None,
                None,
                state.active_popup == ActivePopup::SortMenu,
                88.0,
            );
            if sort_resp.clicked() {
                state.toggle_popup(ActivePopup::SortMenu);
                pop.toggled_this_frame = true;
            }
            if state.active_popup == ActivePopup::SortMenu {
                pop.anchor = Some(sort_resp.rect);
            }
        });
    });
}

fn render_filter_bar_medal(ui: &mut Ui, state: &mut RewindUiState) {
    let games = state.dynamic_games();
    let mut items: Vec<(FilterPill, String)> = Vec::with_capacity(8);
    items.push((FilterPill::AllClips, tr_ui("All Clips").to_owned()));
    items.push((FilterPill::Favorites, tr_ui("Favorites").to_owned()));
    for g in games.iter().take(6) {
        items.push((FilterPill::Game(g.name.clone()), g.name.clone()));
    }

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let count = items.len();
        for (idx, (pill, label)) in items.into_iter().enumerate() {
            let active = state.filter_pill == pill;
            let disp = truncate_text(&label, 16);
            let text_w = ui
                .painter()
                .layout_no_wrap(disp.clone(), FontId::proportional(13.0), text_primary())
                .size()
                .x;
            let (rect, resp) =
                ui.allocate_exact_size(Vec2::new(text_w + 20.0, 30.0), Sense::click());
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &label)
            });
            if resp.hovered() && !active {
                ui.painter()
                    .rect_filled(rect.shrink2(Vec2::new(2.0, 2.0)), Rounding::same(6.0), card_hover());
            }
            let col = if active || resp.hovered() {
                text_primary()
            } else {
                text_muted()
            };
            ui.painter().text(
                Pos2::new(rect.left() + 10.0, rect.center().y - 1.0),
                egui::Align2::LEFT_CENTER,
                disp,
                FontId::proportional(13.0),
                col,
            );
            if active {
                ui.painter().line_segment(
                    [
                        Pos2::new(rect.left() + 8.0, rect.bottom() - 1.5),
                        Pos2::new(rect.right() - 8.0, rect.bottom() - 1.5),
                    ],
                    Stroke::new(2.0_f32, text_primary()),
                );
            }
            if idx + 1 < count {
                ui.painter().circle_filled(
                    Pos2::new(rect.right() + 3.0, rect.center().y - 1.0),
                    1.4,
                    text_dim(),
                );
            }
            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                state.filter_pill = pill;
            }
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let font = FontId::proportional(12.0);
            let mut seg_widths = [0.0_f32; 3];
            let mut sort_total = 6.0_f32;
            for (i, order) in SortOrder::ALL.iter().enumerate() {
                let tw = ui
                    .painter()
                    .layout_no_wrap(order.label().to_owned(), font.clone(), text_muted())
                    .size()
                    .x;
                seg_widths[i] = tw + 18.0;
                sort_total += seg_widths[i];
            }
            let (sort_rect, _) = ui.allocate_exact_size(Vec2::new(sort_total, 28.0), Sense::hover());
            ui.painter().rect_filled(sort_rect, Rounding::same(8.0), pill_bg());
            ui.painter().rect_stroke(
                sort_rect,
                Rounding::same(8.0),
                Stroke::new(1.0_f32, border_col()),
            );
            let mut seg_x = sort_rect.left() + 3.0;
            for (i, order) in SortOrder::ALL.iter().enumerate() {
                let seg_rect = Rect::from_min_size(
                    Pos2::new(seg_x, sort_rect.top() + 3.0),
                    Vec2::new(seg_widths[i], 22.0),
                );
                let active = state.sort_order == *order;
                let resp = ui.interact(
                    seg_rect,
                    Id::new(("medal_sort_seg", i)),
                    Sense::click(),
                );
                if active {
                    ui.painter()
                        .rect_filled(seg_rect, Rounding::same(6.0), track_bg());
                    ui.painter().rect_stroke(
                        seg_rect,
                        Rounding::same(6.0),
                        Stroke::new(1.0_f32, border_bright()),
                    );
                } else if resp.hovered() {
                    ui.painter()
                        .rect_filled(seg_rect, Rounding::same(6.0), card_hover());
                }
                ui.painter().text(
                    seg_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    order.label(),
                    font.clone(),
                    if active || resp.hovered() {
                        text_primary()
                    } else {
                        text_muted()
                    },
                );
                if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    state.sort_order = *order;
                }
                seg_x += seg_widths[i];
            }

            let (view_rect, _) = ui.allocate_exact_size(Vec2::new(58.0, 28.0), Sense::hover());
            ui.painter().rect_filled(view_rect, Rounding::same(8.0), pill_bg());
            ui.painter().rect_stroke(
                view_rect,
                Rounding::same(8.0),
                Stroke::new(1.0_f32, border_col()),
            );
            let grid_r = Rect::from_min_size(Pos2::new(view_rect.left() + 3.0, view_rect.top() + 3.0), Vec2::new(25.0, 22.0));
            let list_r = Rect::from_min_size(Pos2::new(grid_r.right() + 2.0, view_rect.top() + 3.0), Vec2::new(25.0, 22.0));
            let grid_resp = ui.interact(grid_r, Id::new("medal_view_grid"), Sense::click());
            let list_resp = ui.interact(list_r, Id::new("medal_view_list"), Sense::click());
            if state.view_mode == ViewMode::Grid {
                ui.painter().rect_filled(grid_r, Rounding::same(6.0), track_bg());
            }
            if state.view_mode == ViewMode::List {
                ui.painter().rect_filled(list_r, Rounding::same(6.0), track_bg());
            }
            paint_icon(
                ui.painter(),
                grid_r.shrink(5.5),
                UiIcon::Grid,
                if state.view_mode == ViewMode::Grid || grid_resp.hovered() {
                    text_primary()
                } else {
                    text_muted()
                },
            );
            paint_icon(
                ui.painter(),
                list_r.shrink(5.5),
                UiIcon::List,
                if state.view_mode == ViewMode::List || list_resp.hovered() {
                    text_primary()
                } else {
                    text_muted()
                },
            );
            if grid_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                state.view_mode = ViewMode::Grid;
            }
            if list_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                state.view_mode = ViewMode::List;
            }
        });
    });
}

fn render_clips_collection(
    ui: &mut Ui,
    state: &mut RewindUiState,
    clips: &[ClipRecord],
    now_secs: f64,
) {
    if clips.is_empty() {
        ui.add_space(36.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(tr_ui("No clips match your current filter"))
                    .size(15.0)
                    .color(text_muted()),
            );
        });
        return;
    }

    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let medal = is_medal_theme();
    let now_unix = rewind::win_ffi::unix_now_secs();
    let (ctrl_held, shift_held) = ui
        .ctx()
        .input(|i| (i.modifiers.command, i.modifiers.shift));
    let mut card_clicked = false;

    if state.selected_clip_id.is_none()
        && state.rename_modal_clip.is_none()
        && !state.show_close_recording_notice
        && state.clip_context_menu.is_none()
        && !ui.ctx().wants_keyboard_input()
    {
        let (esc, ctrl_a) = ui.ctx().input(|i| {
            (
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::A) && i.modifiers.command,
            )
        });
        if esc && (!state.selected_clips.is_empty() || state.bulk_delete_confirm) {
            state.clear_clip_selection();
        } else if ctrl_a {
            state.bulk_delete_confirm = false;
            state.selected_clips.clear();
            state.selected_clips.extend(clips.iter().map(|c| c.id));
            state.clip_select_anchor = Some(0);
        }
    }
    let selection_active = !state.selected_clips.is_empty();

    if state.view_mode == ViewMode::List {
        for (idx, clip) in clips.iter().enumerate() {
            let row_w = ui.available_width();
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(row_w, 56.0), Sense::click());
            if idx == 0 {
                ui.ctx()
                    .data_mut(|d| d.insert_temp(Id::new("tour_first_clip_rect"), rect));
            }
            let selected = state.clip_selected(clip.id);
            ui.painter().rect_filled(
                rect,
                Rounding::same(8.0),
                if selected {
                    if medal { pill_bg() } else { Color32::from_rgb(24, 24, 27) }
                } else if resp.hovered() {
                    card_hover()
                } else {
                    card_bg()
                },
            );
            ui.painter().rect_stroke(
                rect.shrink(if selected { 0.75 } else { 0.0 }),
                Rounding::same(8.0),
                Stroke::new(
                    if selected { 1.5_f32 } else { 1.0_f32 },
                    if selected {
                        Color32::from_rgb(250, 250, 250)
                    } else if resp.hovered() {
                        border_bright()
                    } else {
                        border_col()
                    },
                ),
            );

            let thumb =
                Rect::from_min_size(Pos2::new(rect.left() + 8.0, rect.top() + 8.0), Vec2::new(72.0, 40.0));
            if let Some(tex) = state.get_or_load_thumbnail(ui.ctx(), &clip.thumb_path) {
                paint_rounded_image(
                    ui.painter(),
                    tex.id(),
                    thumb,
                    Rounding::same(5.0),
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            } else {
                paint_empty_thumb_surface(ui.painter(), thumb, Rounding::same(5.0));
            }

            ui.painter().text(
                Pos2::new(thumb.right() + 12.0, rect.top() + 19.0),
                egui::Align2::LEFT_CENTER,
                &clip.title,
                ui_semibold(13.5),
                text_primary(),
            );
            let mb = clip.size_bytes as f32 / (1024.0 * 1024.0);
            ui.painter().text(
                Pos2::new(thumb.right() + 12.0, rect.top() + 37.0),
                egui::Align2::LEFT_CENTER,
                format!(
                    "{}  •  {}  •  {}  •  {:.1} MB",
                    clip.game,
                    clip.relative_time(now_unix),
                    clip.duration_str(),
                    mb
                ),
                FontId::proportional(12.0),
                text_muted(),
            );

            let cb_hit = Rect::from_min_size(
                Pos2::new(thumb.left() + 4.0, thumb.top() + 4.0),
                Vec2::splat(22.0),
            );
            let cb_resp = ui.interact(cb_hit, Id::new(("list_cb", clip.id)), Sense::click());
            let cb_hov_t = ui.ctx().animate_bool_with_time(
                Id::new(("list_cb_hov", clip.id)),
                cb_resp.hovered(),
                0.14,
            );
            if selected || selection_active || resp.hovered() || cb_resp.hovered() {
                paint_clip_checkbox_badge(
                    ui.painter(),
                    cb_hit,
                    selected,
                    cb_hov_t,
                    accent.color(),
                );
            }
            let cb_clicked = cb_resp.on_hover_cursor(CursorIcon::PointingHand).clicked();

            let star_r =
                Rect::from_center_size(Pos2::new(rect.right() - 26.0, rect.center().y), Vec2::splat(24.0));
            let star_resp = ui.interact(star_r, Id::new(("list_star", clip.id)), Sense::click());
            paint_icon(
                ui.painter(),
                star_r.shrink(5.0),
                if clip.favorite {
                    UiIcon::StarFilled
                } else {
                    UiIcon::StarOutline
                },
                if clip.favorite {
                    if medal { text_primary() } else { STAR_GOLD }
                } else {
                    text_dim()
                },
            );

            if cb_clicked {
                card_clicked = true;
                apply_clip_click(state, clips, idx, ctrl_held, shift_held);
            } else if star_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                card_clicked = true;
                state.dispatch_ipc(IpcRequest::ToggleFavorite { id: clip.id }, now_secs);
            } else if resp.secondary_clicked() {
                card_clicked = true;
                if let Some(pos) = ui.ctx().pointer_interact_pos() {
                    state.clip_context_menu = Some((clip.id, pos));
                }
            } else if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                card_clicked = true;
                if ctrl_held || shift_held {
                    apply_clip_click(state, clips, idx, ctrl_held, shift_held);
                } else {
                    state.clear_clip_selection();
                    state.clip_context_menu = None;
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(Id::new("medal_modal_origin_rect"), thumb));
                    state.open_clip_modal_with_ctx(ui.ctx(), clip, now_secs);
                }
            }
            ui.add_space(8.0);
        }
        clear_selection_on_empty_space(ui, state, selection_active, card_clicked);
        return;
    }

    let cols = 4;
    let gap = 14.0;
    let card_w = ((ui.available_width() - gap * (cols - 1) as f32) / cols as f32).max(160.0);
    let thumb_h = card_w * 9.0 / 16.0;
    let footer_h = 60.0;
    let card_h = thumb_h + footer_h;
    let row_h = card_h + 14.0;
    let total_rows = clips.len().div_ceil(cols);
    let start_y = ui.cursor().top();
    let clip_r = ui.clip_rect();
    let first_vis = (((clip_r.top() - start_y) / row_h).floor().max(0.0) as usize).min(total_rows);
    let end_vis = (((clip_r.bottom() - start_y) / row_h).ceil().max(0.0) as usize).min(total_rows);
    if first_vis > 0 {
        ui.add_space(first_vis as f32 * row_h);
    }

    for (row_idx, row) in clips
        .chunks(cols)
        .enumerate()
        .skip(first_vis)
        .take(end_vis.saturating_sub(first_vis))
    {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (col_idx, clip) in row.iter().enumerate() {
                let (card_rect, card_resp) =
                    ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click());
                if row_idx == 0 && col_idx == 0 {
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(Id::new("tour_first_clip_rect"), card_rect));
                }
                let hovered = card_resp.hovered();
                let hover_t = ui.ctx().animate_bool_with_time(
                    Id::new(("clip_card_hov", clip.id)),
                    hovered,
                    0.14,
                );
                if !card_frameless() && hover_t > 0.01 {
                    let card_shadow = Shadow {
                        offset: Vec2::new(0.0, 4.0 + hover_t * 4.0),
                        blur: 14.0 * hover_t,
                        spread: 0.0,
                        color: Color32::from_rgba_unmultiplied(
                            0,
                            0,
                            0,
                            (96.0 * hover_t) as u8,
                        ),
                    };
                    ui.painter()
                        .add(card_shadow.as_shape(card_rect, Rounding::same(10.0)));
                }

                let thumb_rect = Rect::from_min_max(
                    card_rect.left_top(),
                    Pos2::new(card_rect.right(), card_rect.top() + thumb_h),
                );
                let top_round = Rounding {
                    nw: 10.0,
                    ne: 10.0,
                    sw: 0.0,
                    se: 0.0,
                };
                let thumb_tex = state.get_or_load_thumbnail(ui.ctx(), &clip.thumb_path);
                let thumb_fade = ui.ctx().animate_bool_with_time(
                    Id::new(("grid_thumb_fade", clip.id)),
                    thumb_tex.is_some(),
                    0.18,
                );
                if let Some(tex) = thumb_tex {
                    if thumb_fade < 0.99 {
                        paint_empty_thumb_surface(ui.painter(), thumb_rect, top_round);
                    }
                    let uv_pad = hover_t * 0.012;
                    paint_rounded_image(
                        ui.painter(),
                        tex.id(),
                        thumb_rect,
                        top_round,
                        Rect::from_min_max(
                            Pos2::new(uv_pad, uv_pad),
                            Pos2::new(1.0 - uv_pad, 1.0 - uv_pad),
                        ),
                        Color32::from_rgba_unmultiplied(255, 255, 255, (255.0 * thumb_fade) as u8),
                    );
                } else {
                    paint_empty_thumb_surface(ui.painter(), thumb_rect, top_round);
                }

                let selected = state.clip_selected(clip.id);
                if selected {
                    ui.painter().rect_filled(
                        thumb_rect,
                        top_round,
                        Color32::from_rgba_unmultiplied(9, 9, 11, 80),
                    );
                }

                let footer_rect = Rect::from_min_max(
                    Pos2::new(card_rect.left(), card_rect.top() + thumb_h),
                    card_rect.right_bottom(),
                );
                let vig_h = (thumb_h * 0.34).min(46.0);
                let vig_rect = Rect::from_min_max(
                    Pos2::new(thumb_rect.left(), thumb_rect.bottom() - vig_h),
                    thumb_rect.right_bottom(),
                );
                let mut vig_mesh = egui::Mesh::default();
                let top_c = Color32::TRANSPARENT;
                let bot_c = Color32::from_rgba_unmultiplied(9, 9, 11, 152);
                vig_mesh.colored_vertex(vig_rect.left_top(), top_c);
                vig_mesh.colored_vertex(vig_rect.right_top(), top_c);
                vig_mesh.colored_vertex(vig_rect.right_bottom(), bot_c);
                vig_mesh.colored_vertex(vig_rect.left_bottom(), bot_c);
                vig_mesh.add_triangle(0, 1, 2);
                vig_mesh.add_triangle(0, 2, 3);
                ui.painter().with_clip_rect(thumb_rect).add(Shape::mesh(vig_mesh));

                ui.painter().rect_filled(
                    footer_rect,
                    Rounding {
                        nw: 0.0,
                        ne: 0.0,
                        sw: 10.0,
                        se: 10.0,
                    },
                    if selected {
                        if medal { pill_bg() } else { Color32::from_rgb(24, 24, 27) }
                    } else {
                        lerp_color(card_bg(), card_hover(), hover_t)
                    },
                );
                ui.painter().line_segment(
                    [
                        Pos2::new(thumb_rect.left() + 1.0, thumb_rect.bottom()),
                        Pos2::new(thumb_rect.right() - 1.0, thumb_rect.bottom()),
                    ],
                    Stroke::new(
                        1.0_f32,
                        if medal {
                            divider_col()
                        } else {
                            Color32::from_rgba_unmultiplied(255, 255, 255, 16)
                        },
                    ),
                );
                ui.painter().rect_stroke(
                    card_rect.shrink(if selected { 0.75 } else { 0.0 }),
                    Rounding::same(10.0),
                    Stroke::new(
                        if selected { 1.5_f32 } else { 1.0_f32 },
                        if selected {
                            Color32::from_rgb(250, 250, 250)
                        } else {
                            lerp_color(
                                if medal {
                                    border_col()
                                } else {
                                    Color32::from_rgba_unmultiplied(255, 255, 255, 26)
                                },
                                border_bright(),
                                hover_t,
                            )
                        },
                    ),
                );

                let cb_hit = Rect::from_min_size(
                    Pos2::new(thumb_rect.left() + 8.0, thumb_rect.top() + 8.0),
                    Vec2::splat(22.0),
                );
                let cb_resp = ui.interact(cb_hit, Id::new(("clip_cb", clip.id)), Sense::click());
                let cb_hov_t = ui.ctx().animate_bool_with_time(
                    Id::new(("clip_cb_hov", clip.id)),
                    cb_resp.hovered(),
                    0.14,
                );
                if selected || selection_active || hovered || cb_resp.hovered() {
                    paint_clip_checkbox_badge(
                        ui.painter(),
                        cb_hit,
                        selected,
                        cb_hov_t,
                        accent.color(),
                    );
                }
                let cb_clicked = cb_resp.on_hover_cursor(CursorIcon::PointingHand).clicked();

                let dur_str = clip.duration_str();
                let dur_w = (ui
                    .painter()
                    .layout_no_wrap(dur_str.clone(), FontId::proportional(10.5), text_primary())
                    .size()
                    .x
                    + 12.0)
                    .max(34.0);
                let dur_r = Rect::from_min_size(
                    Pos2::new(thumb_rect.right() - dur_w - 8.0, thumb_rect.bottom() - 24.0),
                    Vec2::new(dur_w, 18.0),
                );
                ui.painter().rect_filled(
                    dur_r,
                    Rounding::same(5.0),
                    Color32::from_rgba_unmultiplied(9, 9, 11, 224),
                );
                ui.painter().rect_stroke(
                    dur_r,
                    Rounding::same(5.0),
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 28)),
                );
                ui.painter().text(
                    dur_r.center(),
                    egui::Align2::CENTER_CENTER,
                    dur_str,
                    ui_semibold(10.5),
                    text_primary(),
                );

                let folder_box = Rect::from_min_size(
                    Pos2::new(thumb_rect.right() - 56.0, thumb_rect.top() + 8.0),
                    Vec2::splat(22.0),
                );
                let folder_resp = ui.interact(
                    folder_box,
                    Id::new(("clip_folder", clip.id)),
                    Sense::click(),
                );
                let folder_hov_t = ui.ctx().animate_bool_with_time(
                    Id::new(("clip_folder_hov", clip.id)),
                    folder_resp.hovered(),
                    0.14,
                );
                if hovered || folder_resp.hovered() {
                    paint_corner_glass_badge(ui.painter(), folder_box, folder_hov_t);
                    paint_icon(
                        ui.painter(),
                        folder_box.shrink(5.0),
                        UiIcon::Folder,
                        lerp_color(text_muted(), text_primary(), folder_hov_t),
                    );
                }

                let star_box = Rect::from_min_size(
                    Pos2::new(thumb_rect.right() - 30.0, thumb_rect.top() + 8.0),
                    Vec2::splat(22.0),
                );
                let star_resp = ui.interact(star_box, Id::new(("clip_star", clip.id)), Sense::click());
                let star_hov_t = ui.ctx().animate_bool_with_time(
                    Id::new(("clip_star_hov", clip.id)),
                    star_resp.hovered(),
                    0.14,
                );
                if clip.favorite || hovered || star_resp.hovered() {
                    paint_corner_glass_badge(ui.painter(), star_box, star_hov_t);
                    paint_icon(
                        ui.painter(),
                        star_box.shrink(5.0),
                        if clip.favorite {
                            UiIcon::StarFilled
                        } else {
                            UiIcon::StarOutline
                        },
                        if clip.favorite {
                            if medal { text_primary() } else { STAR_GOLD }
                        } else {
                            lerp_color(text_muted(), text_primary(), star_hov_t)
                        },
                    );
                }

                let display_title = friendly_clip_title(&clip.title, &clip.game);
                let title_font = if medal { FontId::proportional(13.5) } else { ui_semibold(13.0) };
                let title = fit_text_width(
                    ui.painter(),
                    &display_title,
                    title_font.clone(),
                    (card_w - 36.0).max(40.0),
                );
                let title_galley = ui.painter().layout_no_wrap(
                    title,
                    title_font,
                    text_primary(),
                );
                let title_w = (title_galley.size().x + 26.0).min(card_w - 16.0);
                let title_r = Rect::from_min_size(
                    Pos2::new(footer_rect.left() + 8.0, footer_rect.top() + 7.0),
                    Vec2::new(title_w, 22.0),
                );
                let title_resp = ui.interact(title_r, Id::new(("clip_title", clip.id)), Sense::click());
                let title_hov = title_resp.hovered();
                if title_hov {
                    ui.painter().rect_filled(
                        title_r,
                        Rounding::same(5.0),
                        Color32::from_rgba_unmultiplied(255, 255, 255, 16),
                    );
                    ui.painter().rect_stroke(
                        title_r,
                        Rounding::same(5.0),
                        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 26)),
                    );
                }
                ui.painter().galley(
                    Pos2::new(
                        title_r.left() + 4.0,
                        title_r.center().y - title_galley.size().y * 0.5,
                    ),
                    title_galley,
                    text_primary(),
                );
                if title_hov {
                    let pen_r = Rect::from_center_size(
                        Pos2::new(title_r.right() - 10.0, title_r.center().y),
                        Vec2::splat(11.0),
                    );
                    paint_icon(ui.painter(), pen_r, UiIcon::Edit, text_primary());
                }

                let mini_r = Rect::from_min_size(
                    Pos2::new(footer_rect.left() + 12.0, footer_rect.top() + 33.0),
                    Vec2::splat(14.0),
                );
                paint_game_badge(ui, state, mini_r, &clip.game, accent.color());
                ui.painter().text(
                    Pos2::new(mini_r.right() + 7.0, mini_r.center().y),
                    egui::Align2::LEFT_CENTER,
                    format!("{}  •  {}", truncate_text(&clip.game, 12), clip.relative_time(now_unix)),
                    FontId::proportional(11.0),
                    text_muted(),
                );

                let res_badge = clip.resolution_badge();
                if hovered || res_badge != "1080p" {
                    let res_w = if res_badge.len() <= 2 { 26.0 } else { 38.0 };
                    let res_r = Rect::from_min_size(
                        Pos2::new(footer_rect.right() - res_w - 10.0, footer_rect.top() + 31.0),
                        Vec2::new(res_w, 18.0),
                    );
                    ui.painter().rect_filled(
                        res_r,
                        Rounding::same(5.0),
                        if medal {
                            pill_bg()
                        } else {
                            icon_box_bg()
                        },
                    );
                    if !medal {
                        ui.painter().rect_stroke(
                            res_r,
                            Rounding::same(5.0),
                            Stroke::new(1.0_f32, border_col()),
                        );
                    }
                    ui.painter().text(
                        res_r.center(),
                        egui::Align2::CENTER_CENTER,
                        res_badge,
                        FontId::proportional(10.0),
                        text_muted(),
                    );
                }

                let ptr_pos = ui
                    .ctx()
                    .pointer_interact_pos()
                    .unwrap_or(Pos2::new(-1.0, -1.0));
                if cb_clicked {
                    card_clicked = true;
                    apply_clip_click(
                        state,
                        clips,
                        row_idx * cols + col_idx,
                        ctrl_held,
                        shift_held,
                    );
                } else if star_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    card_clicked = true;
                    state.dispatch_ipc(IpcRequest::ToggleFavorite { id: clip.id }, now_secs);
                } else if folder_resp
                    .on_hover_text(tr_ui("Show folder location"))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    card_clicked = true;
                    reveal_clip_with_toast(state, &clip.file_path, now_secs);
                } else if title_resp
                    .on_hover_text(tr_ui("Click to rename"))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    state.rename_modal_clip = Some((clip.id, clip.title.clone()));
                    state.rename_modal_just_opened = true;
                } else if card_resp.secondary_clicked() {
                    card_clicked = true;
                    if let Some(pos) = ui.ctx().pointer_interact_pos() {
                        state.clip_context_menu = Some((clip.id, pos));
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(Id::new("ctx_menu_opened_frame"), true));
                    }
                } else if card_resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
                    && !cb_hit.contains(ptr_pos)
                    && !star_box.contains(ptr_pos)
                    && !folder_box.contains(ptr_pos)
                    && !title_r.contains(ptr_pos)
                {
                    card_clicked = true;
                    if ctrl_held || shift_held {
                        apply_clip_click(
                            state,
                            clips,
                            row_idx * cols + col_idx,
                            ctrl_held,
                            shift_held,
                        );
                    } else {
                        state.clear_clip_selection();
                        state.clip_context_menu = None;
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(Id::new("medal_modal_origin_rect"), thumb_rect));
                        state.open_clip_modal_with_ctx(ui.ctx(), clip, now_secs);
                    }
                }
            }
        });
        ui.add_space(14.0);
    }
    if end_vis < total_rows {
        ui.add_space((total_rows - end_vis) as f32 * row_h);
    }
    clear_selection_on_empty_space(ui, state, selection_active, card_clicked);
}

fn apply_clip_click(
    state: &mut RewindUiState,
    clips: &[ClipRecord],
    idx: usize,
    ctrl: bool,
    shift: bool,
) {
    let Some(clip) = clips.get(idx) else {
        return;
    };
    if shift && !ctrl {
        let anchor = state.clip_select_anchor.unwrap_or(idx);
        state.select_clip_range(clips, anchor, idx);
    } else {
        state.toggle_clip_selection(clip.id, idx);
    }
}

fn clear_selection_on_empty_space(
    ui: &Ui,
    state: &mut RewindUiState,
    selection_active: bool,
    card_clicked: bool,
) {
    if !selection_active || card_clicked {
        return;
    }
    if !ui.ctx().input(|i| i.pointer.primary_clicked()) {
        return;
    }
    let Some(pos) = ui.ctx().pointer_interact_pos() else {
        return;
    };
    let over_bar = ui
        .ctx()
        .data(|d| d.get_temp::<Rect>(Id::new("bulk_bar_rect")))
        .map(|r| r.contains(pos))
        .unwrap_or(false);
    if !over_bar && ui.clip_rect().contains(pos) {
        state.clear_clip_selection();
    }
}

fn paint_corner_glass_badge(painter: &egui::Painter, rect: Rect, hov_t: f32) {
    let bg = lerp_color(
        Color32::from_rgba_unmultiplied(20, 20, 22, 220),
        Color32::from_rgba_unmultiplied(32, 32, 34, 238),
        hov_t,
    );
    let border_a = (34.0 + hov_t * 44.0) as u8;
    painter.rect_filled(rect, Rounding::same(6.0), bg);
    painter.rect_stroke(
        rect,
        Rounding::same(6.0),
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, border_a)),
    );
}

fn paint_clip_checkbox_badge(
    painter: &egui::Painter,
    hit: Rect,
    checked: bool,
    hov_t: f32,
    accent: Color32,
) {
    if checked {
        let fill = lerp_color(accent, Color32::WHITE, hov_t * 0.14);
        painter.rect_filled(hit, Rounding::same(6.0), fill);
        painter.rect_stroke(
            hit,
            Rounding::same(6.0),
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 90)),
        );
        paint_icon(painter, hit.shrink(5.0), UiIcon::Check, contrasting_fg(fill));
    } else {
        paint_corner_glass_badge(painter, hit, hov_t);
        let inner = Rect::from_center_size(hit.center(), Vec2::splat(12.0));
        let stroke_col = lerp_color(
            Color32::from_rgba_unmultiplied(255, 255, 255, 85),
            Color32::from_rgba_unmultiplied(255, 255, 255, 165),
            hov_t,
        );
        painter.rect_stroke(inner, Rounding::same(3.5), Stroke::new(1.2_f32, stroke_col));
    }
}

fn bulk_bar_divider(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(1.0, 16.0), Sense::hover());
    ui.painter().line_segment(
        [r.center_top(), r.center_bottom()],
        Stroke::new(1.0_f32, divider_col()),
    );
}

fn bulk_bar_button(ui: &mut Ui, label: &str, destructive: bool) -> bool {
    let label = tr_ui(label);
    let text_w = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(12.0), text_primary())
        .size()
        .x;
    let w = (text_w + 22.0).max(52.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let hovered = resp.hovered();
    let (fill, stroke, text_col) = if destructive {
        (
            if hovered {
                Color32::from_rgba_unmultiplied(153, 27, 27, 175)
            } else {
                Color32::from_rgba_unmultiplied(127, 29, 29, 95)
            },
            Color32::from_rgba_unmultiplied(239, 68, 68, 160),
            Color32::from_rgb(252, 165, 165),
        )
    } else {
        (
            if hovered {
                nav_hover_bg()
            } else {
                Color32::TRANSPARENT
            },
            if hovered {
                border_bright()
            } else {
                Color32::TRANSPARENT
            },
            text_primary(),
        )
    };
    ui.painter().rect_filled(rect, Rounding::same(6.0), fill);
    if stroke.a() > 0 {
        ui.painter()
            .rect_stroke(rect, Rounding::same(6.0), Stroke::new(1.0_f32, stroke));
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(12.0),
        text_col,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn render_bulk_action_bar(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    now_secs: f64,
    blocked: bool,
) {
    let active = state.should_show_bulk_action_bar(blocked);
    let spring_id = Id::new("bulk_bar_spring");
    let count_cache_id = Id::new("bulk_bar_last_count");

    let count = if active {
        let c = state.selected_clips.len();
        ctx.data_mut(|d| d.insert_temp(count_cache_id, c));
        c
    } else {
        ctx.data(|d| d.get_temp::<usize>(count_cache_id).unwrap_or(0))
    };

    let (mut y_pos, mut y_vel) =
        ctx.data_mut(|d| d.get_temp::<(f32, f32)>(spring_id).unwrap_or((56.0, 0.0)));

    if !active && (count == 0 || y_pos >= 50.0 || blocked) {
        ctx.data_mut(|d| {
            d.insert_temp(spring_id, (56.0_f32, 0.0_f32));
            if !active {
                d.insert_temp(count_cache_id, 0_usize);
            }
        });
        ctx.data_mut(|d| d.insert_temp(Id::new("bulk_bar_rect"), Rect::NOTHING));
        return;
    }

    let y_target = if active { -22.0_f32 } else { 56.0_f32 };
    let (stiffness, damping) = if active {
        (320.0_f32, 22.0_f32)
    } else {
        (240.0_f32, 28.0_f32)
    };
    let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.033);
    let accel = stiffness * (y_target - y_pos) - damping * y_vel;
    y_vel += accel * dt;
    y_pos += y_vel * dt;
    if !active && y_pos >= 50.0 {
        ctx.data_mut(|d| {
            d.insert_temp(spring_id, (56.0_f32, 0.0_f32));
            d.insert_temp(count_cache_id, 0_usize);
            d.insert_temp(Id::new("bulk_bar_rect"), Rect::NOTHING);
        });
        return;
    }
    ctx.data_mut(|d| d.insert_temp(spring_id, (y_pos, y_vel)));
    let settled = (y_pos - y_target).abs() < 0.15 && y_vel.abs() < 1.0;
    if !settled {
        ctx.request_repaint();
    }
    let alpha = ((56.0 - y_pos) / 78.0).clamp(0.0, 1.0);

    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let all_favorite = active
        && state.selected_clips.iter().all(|id| {
            state
                .snapshot
                .clips
                .iter()
                .find(|c| c.id == *id)
                .map(|c| c.favorite)
                .unwrap_or(false)
        });

    let mut label_buf = std::mem::take(&mut state.bulk_label_buf);
    label_buf.clear();
    {
        use std::fmt::Write as _;
        let _ = write!(label_buf, "{count} selected");
    }

    let mut bar_rect = Rect::NOTHING;
    egui::Area::new(Id::new("bulk_action_bar"))
        .order(Order::Foreground)
        .constrain(false)
        .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, y_pos))
        .show(ctx, |ui| {
            ui.set_opacity(alpha);
            if !active {
                ui.disable();
            }
            let bg_idx = ui.painter().add(Shape::Noop);
            let bar_ac = sweep_color(
                Pos2::new(
                    ctx.screen_rect().center().x,
                    ctx.screen_rect().bottom() + y_pos - 18.0,
                ),
                accent.color(),
            );
            let frame_resp = egui::Frame::none()
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::new(1.0_f32, bar_ac))
                .rounding(Rounding::same(10.0))
                .inner_margin(Margin::symmetric(12.0, 7.0))
                .shadow(Shadow {
                    offset: Vec2::new(0.0, 10.0),
                    blur: 28.0,
                    spread: 2.0,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, (145.0 * alpha) as u8),
                })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(
                            RichText::new(&label_buf)
                                .size(13.0)
                                .strong()
                                .color(text_primary()),
                        );
                        bulk_bar_divider(ui);
                        if state.bulk_delete_confirm {
                            ui.label(
                                RichText::new(tr_ui("Delete permanently?"))
                                    .size(12.0)
                                    .color(Color32::from_rgb(252, 165, 165)),
                            );
                            if bulk_bar_button(ui, tr_ui("Cancel"), false) {
                                state.bulk_delete_confirm = false;
                            }
                            if hold_confirm_pill(
                                ui,
                                Id::new("bulk_del_hold"),
                                None,
                                tr_ui("Hold to Delete"),
                                Color32::from_rgb(244, 63, 94),
                                Color32::from_rgba_unmultiplied(239, 68, 68, 34),
                                None,
                            ) {
                                let ids = std::mem::take(&mut state.selected_clips);
                                for id in ids {
                                    state.dispatch_ipc(IpcRequest::DeleteClip { id }, now_secs);
                                }
                                state.clip_select_anchor = None;
                                state.bulk_delete_confirm = false;
                            }
                        } else {
                            if bulk_bar_button(ui, "Export to Folder", false) {
                                let files: Vec<String> = state
                                    .selected_clips
                                    .iter()
                                    .filter_map(|id| {
                                        state
                                            .snapshot
                                            .clips
                                            .iter()
                                            .find(|c| c.id == *id)
                                            .map(|c| c.file_path.clone())
                                    })
                                    .collect();
                                if !files.is_empty() && state.bulk_export_rx.is_none() {
                                    let (tx, rx) = std::sync::mpsc::channel();
                                    state.bulk_export_rx = Some(rx);
                                    std::thread::spawn(move || {
                                        if let Some(dest) = rewind::win_ffi::pick_export_folder_dialog() {
                                            let dest = std::path::PathBuf::from(dest);
                                            let mut ok = 0_usize;
                                            let mut fail = 0_usize;
                                            for f in files {
                                                let src = std::path::PathBuf::from(f);
                                                match src.file_name() {
                                                    Some(name) => {
                                                        if std::fs::copy(&src, dest.join(name)).is_ok() {
                                                            ok += 1;
                                                        } else {
                                                            fail += 1;
                                                        }
                                                    }
                                                    None => fail += 1,
                                                }
                                            }
                                            let _ = tx.send((ok, fail));
                                        }
                                    });
                                }
                            }
                            bulk_bar_divider(ui);
                            let fav_label = if all_favorite { "Unfavorite" } else { "Favorite" };
                            if bulk_bar_button(ui, fav_label, false) {
                                let ids = state.selected_clips.clone();
                                for id in ids {
                                    let is_fav = state
                                        .snapshot
                                        .clips
                                        .iter()
                                        .find(|c| c.id == id)
                                        .map(|c| c.favorite)
                                        .unwrap_or(false);
                                    if is_fav != all_favorite {
                                        state.dispatch_ipc(
                                            IpcRequest::ToggleFavorite { id },
                                            now_secs,
                                        );
                                    }
                                }
                            }
                            bulk_bar_divider(ui);
                            if bulk_bar_button(ui, "Delete", true) {
                                state.bulk_delete_confirm = true;
                            }
                            bulk_bar_divider(ui);
                            if bulk_bar_button(ui, "Clear", false) {
                                state.clear_clip_selection();
                            }
                        }
                    });
                });
            let f_rect = frame_resp.response.rect;
            let shapes =
                build_swept_panel_shapes(f_rect, popover_bg(), ui_pal_new().popover_bg, 10.0);
            ui.painter()
                .with_clip_rect(f_rect)
                .set(bg_idx, Shape::Vec(shapes));
            bar_rect = f_rect;
        });
    state.bulk_label_buf = label_buf;
    ctx.data_mut(|d| d.insert_temp(Id::new("bulk_bar_rect"), bar_rect));
}

fn tr_cat(lang: rewind::config::AppLanguage, cat: SettingsCategory) -> &'static str {
    rewind::i18n::tr(lang, cat.label())
}

fn tr_sys(lang: rewind::config::AppLanguage, en: &'static str) -> &'static str {
    rewind::i18n::tr(lang, en)
}

fn settings_medal_icon(cat: SettingsCategory) -> UiIcon {
    match cat {
        SettingsCategory::Capture => UiIcon::Monitor,
        SettingsCategory::Clipping => UiIcon::Clock,
        SettingsCategory::Audio => UiIcon::Speaker,
        SettingsCategory::Hotkeys => UiIcon::Clock,
        SettingsCategory::Games => UiIcon::Grid,
        SettingsCategory::Storage => UiIcon::Folder,
        SettingsCategory::Personalization => UiIcon::Palette,
        SettingsCategory::Discord => UiIcon::Codec,
        SettingsCategory::System => UiIcon::Gear,
        SettingsCategory::Updates => UiIcon::Bell,
    }
}

fn settings_medal_description(cat: SettingsCategory) -> &'static str {
    match cat {
        SettingsCategory::Capture => {
            "Choose how Rewind records your gameplay, from resolution and frame rate to encoder quality."
        }
        SettingsCategory::Clipping => "Choose how clips are captured, saved, and trimmed.",
        SettingsCategory::Audio => "Control which audio tracks are recorded and how loud they are.",
        SettingsCategory::Hotkeys => {
            "Customize hotkeys for clipping, recording, screenshots, bookmarks, and voice clipping."
        }
        SettingsCategory::Games => {
            "Choose which games are detected and how Rewind behaves when they launch."
        }
        SettingsCategory::Storage => "Manage where clips are saved and how much disk space they can use.",
        SettingsCategory::Personalization => {
            "Change how Rewind looks, including theme, profile, background, and accent color."
        }
        SettingsCategory::Discord => {
            "Show what you are playing in Discord while Rewind is running."
        }
        SettingsCategory::System => "Control startup, tray, language, and system-level behavior.",
        SettingsCategory::Updates => "Check for updates and see what's new in Rewind.",
    }
}

const MEDAL_SETTINGS_GROUPS: &[(&str, &[SettingsCategory])] = &[
    (
        "RECORDING",
        &[
            SettingsCategory::Capture,
            SettingsCategory::Clipping,
            SettingsCategory::Audio,
            SettingsCategory::Hotkeys,
            SettingsCategory::Games,
        ],
    ),
    ("CLOUD & STORAGE", &[SettingsCategory::Storage]),
    (
        "USER SETTINGS",
        &[
            SettingsCategory::Personalization,
            SettingsCategory::Discord,
        ],
    ),
    (
        "APP SETTINGS",
        &[SettingsCategory::System, SettingsCategory::Updates],
    ),
];

fn render_settings_sidebar_medal(ui: &mut Ui, state: &mut RewindUiState) {
    let lang = state.snapshot.config.language;
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        let (box_r, _) = ui.allocate_exact_size(Vec2::new(240.0, 38.0), Sense::hover());
        ui.painter()
            .rect_filled(box_r, Rounding::same(6.0), Color32::from_rgb(0x28, 0x28, 0x29));
        let ic_r = Rect::from_center_size(
            Pos2::new(box_r.left() + 23.0, box_r.center().y),
            Vec2::splat(14.0),
        );
        paint_icon(ui.painter(), ic_r, UiIcon::Search, MEDAL_DIM);
        let edit_r = Rect::from_min_max(
            Pos2::new(box_r.left() + 42.0, box_r.top() + 8.0),
            Pos2::new(box_r.right() - 8.0, box_r.bottom() - 8.0),
        );
        let mut edit_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(edit_r)
                .layout(Layout::left_to_right(Align::Center)),
        );
        edit_ui.add(
            TextEdit::singleline(&mut state.settings_search)
                .id(ui.make_persistent_id("medal_settings_search"))
                .desired_width(edit_r.width())
                .frame(false)
                .hint_text(
                    RichText::new(rewind::i18n::tr(lang, "Search Settings")).color(MEDAL_DIM),
                )
                .font(FontId::proportional(13.0))
                .text_color(MEDAL_PRIMARY),
        );
    });
    ui.add_space(22.0);
    for (gi, &(group_label, cats)) in MEDAL_SETTINGS_GROUPS.iter().enumerate() {
        if gi > 0 {
            ui.add_space(18.0);
        }
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            ui.label(
                RichText::new(rewind::i18n::tr(lang, group_label))
                    .size(10.5)
                    .strong()
                    .color(MEDAL_DIM),
            );
        });
        ui.add_space(4.0);
        for cat in cats.iter().copied() {
            let active =
                state.settings_search.trim().is_empty() && state.settings_category == cat;
            let (row_r, resp) =
                ui.allocate_exact_size(Vec2::new(264.0, 38.0), Sense::click());
            let pill_r = Rect::from_min_max(
                Pos2::new(row_r.left() + 12.0, row_r.top() + 2.0),
                Pos2::new(row_r.right() - 12.0, row_r.bottom() - 2.0),
            );
            if active {
                ui.painter().rect_filled(
                    pill_r,
                    Rounding::same(6.0),
                    Color32::from_rgb(0x43, 0x43, 0x44),
                );
            } else if resp.hovered() {
                ui.painter().rect_filled(
                    pill_r,
                    Rounding::same(6.0),
                    Color32::from_rgb(0x28, 0x28, 0x29),
                );
            }
            let fg_col = if active {
                MEDAL_PRIMARY
            } else if resp.hovered() {
                MEDAL_PRIMARY
            } else {
                MEDAL_TOP_SECONDARY
            };
            let ic_r = Rect::from_center_size(
                Pos2::new(row_r.left() + 31.0, row_r.center().y),
                Vec2::splat(14.5),
            );
            paint_icon(ui.painter(), ic_r, settings_medal_icon(cat), fg_col);
            ui.painter().text(
                Pos2::new(row_r.left() + 47.0, row_r.center().y),
                egui::Align2::LEFT_CENTER,
                tr_cat(lang, cat),
                FontId::proportional(14.0),
                fg_col,
            );
            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                state.settings_category = cat;
                state.settings_search.clear();
            }
        }
    }
}

fn render_settings(
    ui: &mut Ui,
    state: &mut RewindUiState,
    pop: &mut PopoverLayout,
    now_secs: f64,
) {
    let mut cfg_changed = false;
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let hw = state.snapshot.hardware.clone();

    let query = state.settings_search.trim().to_ascii_lowercase();
    let active_cat = state.settings_category;
    let show_cat = |cat: SettingsCategory, keywords: &str| {
        if query.is_empty() {
            active_cat == cat
        } else {
            cat.label().to_ascii_lowercase().contains(&query) || keywords.contains(&query)
        }
    };

    let medal_ui = is_medal_theme();
    let full_h = ui.available_height();
    let side_w = if medal_ui { 264.0 } else { 224.0 };
    if medal_ui {
        let full_r = ui.max_rect();
        let panel = Rect::from_min_size(full_r.left_top(), Vec2::new(side_w, full_h));
        ui.painter()
            .rect_filled(panel, Rounding::ZERO, sidebar_bg());
    }
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = if medal_ui { 0.0 } else { 16.0 };

        ui.allocate_ui_with_layout(
            Vec2::new(side_w, full_h),
            Layout::top_down(Align::Min),
            |ui| {
                ui.set_min_height(full_h);
                if medal_ui {
                    render_settings_sidebar_medal(ui, state);
                    return;
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add_space(4.0);
                    let (icon_r, _) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
                    let s_ic_col = sweep_color(icon_r.center(), accent.color());
                    let prev_tex = ui
                        .ctx()
                        .data(|d| d.get_temp::<(Color32, egui::TextureHandle)>(Id::new("set_app_ic")));
                    let s_tex = match prev_tex {
                        Some((c, t)) if c == s_ic_col => t,
                        _ => {
                            let rgba = rewind::app_icon::render_icon_rgba(s_ic_col, 128);
                            let img = egui::ColorImage::from_rgba_unmultiplied([128, 128], &rgba);
                            let t = ui.ctx().load_texture(
                                "set_app_icon_tex",
                                img,
                                egui::TextureOptions::LINEAR,
                            );
                            ui.ctx()
                                .data_mut(|d| d.insert_temp(Id::new("set_app_ic"), (s_ic_col, t.clone())));
                            t
                        }
                    };
                    ui.painter().image(
                        s_tex.id(),
                        icon_r,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(RichText::new("Rewind").size(13.0).strong().color(text_primary()));
                        ui.label(
                            RichText::new(format!(
                                "v{CURRENT_VERSION} • {:.0} MB",
                                state.snapshot.daemon_ram_mb
                            ))
                            .size(11.0)
                            .color(text_muted()),
                        );
                    });
                });

                ui.add_space(12.0);

                let search_bg_idx = ui.painter().add(Shape::Noop);
                let search_frame = egui::Frame::none()
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::new(1.0_f32, border_col()))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(Margin::symmetric(10.0, 6.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (sr, _) = ui.allocate_exact_size(Vec2::splat(13.0), Sense::hover());
                            paint_icon(ui.painter(), sr, UiIcon::Search, text_muted());
                            ui.add_space(4.0);
                            ui.add(
                                TextEdit::singleline(&mut state.settings_search)
                                    .desired_width(184.0)
                                    .frame(false)
                                    .hint_text(rewind::i18n::tr(
                                        state.snapshot.config.language,
                                        "Find a setting",
                                    ))
                                    .font(FontId::proportional(13.0)),
                            );
                        });
                    });
                let sr_rect = search_frame.response.rect;
                let sr_shapes = build_swept_panel_shapes(sr_rect, pill_bg(), ui_pal_new().pill_bg, 8.0);
                ui.painter().with_clip_rect(sr_rect).set(search_bg_idx, Shape::Vec(sr_shapes));

                ui.add_space(10.0);

                for cat in SettingsCategory::ALL {
                    let active = query.is_empty() && state.settings_category == cat;
                    let (row_r, resp) =
                        ui.allocate_exact_size(Vec2::new(224.0, 34.0), Sense::click());
                    let cat_act_t = ui.ctx().animate_bool_with_time(
                        Id::new(("set_cat_act", cat as u64)),
                        active,
                        0.15,
                    );
                    let cat_hov_t = ui.ctx().animate_bool_with_time(
                        Id::new(("set_cat_hov", cat as u64)),
                        !active && resp.hovered(),
                        0.12,
                    );
                    let cat_ac = sweep_color(row_r.center(), accent.color());
                    if cat_hov_t > 0.01 {
                        ui.painter().rect_filled(
                            row_r,
                            Rounding::same(8.0),
                            Color32::from_rgba_unmultiplied(255, 255, 255, (12.0 * cat_hov_t) as u8),
                        );
                    }
                    if cat_act_t > 0.01 {
                        let ch = card_hover();
                        ui.painter().rect_filled(
                            row_r,
                            Rounding::same(8.0),
                            Color32::from_rgba_unmultiplied(ch.r(), ch.g(), ch.b(), (235.0 * cat_act_t) as u8),
                        );
                        ui.painter().rect_stroke(
                            row_r,
                            Rounding::same(8.0),
                            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, (30.0 * cat_act_t) as u8)),
                        );
                    }
                    let cat_icon = match cat {
                        SettingsCategory::Capture => UiIcon::Monitor,
                        SettingsCategory::Clipping => UiIcon::Clock,
                        SettingsCategory::Audio => UiIcon::Speaker,
                        SettingsCategory::Hotkeys => UiIcon::Clock,
                        SettingsCategory::Games => UiIcon::Grid,
                        SettingsCategory::Storage => UiIcon::Folder,
                        SettingsCategory::Personalization => UiIcon::Palette,
                        SettingsCategory::Discord => UiIcon::Codec,
                        SettingsCategory::System => UiIcon::Gear,
                        SettingsCategory::Updates => UiIcon::Bell,
                    };
                    let ic_r = Rect::from_center_size(
                        Pos2::new(row_r.left() + 18.0, row_r.center().y),
                        Vec2::splat(15.0),
                    );
                    let ic_col = if active { cat_ac } else if resp.hovered() { text_primary() } else { text_muted() };
                    paint_icon(ui.painter(), ic_r, cat_icon, ic_col);
                    ui.painter().text(
                        Pos2::new(row_r.left() + 36.0, row_r.center().y),
                        egui::Align2::LEFT_CENTER,
                        tr_cat(state.snapshot.config.language, cat),
                        if active { ui_semibold(13.0) } else { FontId::proportional(13.0) },
                        if active || resp.hovered() { text_primary() } else { text_muted() },
                    );
                    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        state.settings_category = cat;
                        state.settings_search.clear();
                    }
                }
            },
        );

        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), full_h),
            Layout::top_down(Align::Min),
            |ui| {
                ui.set_min_height(full_h);
                let prev_cat_id = Id::new("settings_cat_prev");
                let prev_cat = ui.ctx().data(|d| d.get_temp::<SettingsCategory>(prev_cat_id));
                if prev_cat != Some(state.settings_category) {
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(prev_cat_id, state.settings_category);
                        let sid = Id::new(("smooth_bounce_scroll", "settings_scroll"));
                        d.remove::<BounceScrollState>(sid);
                    });
                }
                let cat_t = anim_open_progress(
                    ui.ctx(),
                    Id::new("settings_cat_anim"),
                    state.settings_category as u64,
                    now_secs,
                    0.16,
                );
                ui.set_opacity(cat_t);
                smooth_bounce_scroll(ui, "settings_scroll", |ui| {
            ui.add_space((1.0 - cat_t) * 7.0);
            let col_w = if medal_ui {
                960.0_f32.min((ui.available_width() - 48.0).max(320.0))
            } else {
                740.0_f32.min(ui.available_width())
            };
            let pad_l = if medal_ui {
                ((ui.available_width() - col_w) * 0.5).max(0.0)
            } else {
                0.0
            };
            let page_title = if query.is_empty() {
                tr_cat(state.snapshot.config.language, state.settings_category).to_owned()
            } else {
                format!("Search: \"{}\"", state.settings_search.trim())
            };
            ui.horizontal_top(|ui| {
                if pad_l > 0.0 {
                    ui.add_space(pad_l);
                }
                ui.vertical(|ui| {
                    if medal_ui {
                        ui.set_width(col_w);
                    } else {
                        ui.set_max_width(col_w);
                    }
                    ui.add_space(if medal_ui { 32.0 } else { 4.0 });

                    if medal_ui {
                        ui.vertical_centered(|ui| {
                            let (hero_icon, _) =
                                ui.allocate_exact_size(Vec2::splat(46.0), Sense::hover());
                            paint_icon_stroke(
                                ui.painter(),
                                hero_icon,
                                settings_medal_icon(state.settings_category),
                                Color32::from_rgb(0xB3, 0xB1, 0xB6),
                                2.2,
                            );
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new(&page_title)
                                    .size(22.0)
                                    .strong()
                                    .color(text_primary()),
                            );
                            ui.add_space(4.0);
                            let desc = if query.is_empty() {
                                tr_ui(settings_medal_description(state.settings_category))
                            } else {
                                tr_ui("Settings matching your search.")
                            };
                            ui.label(RichText::new(desc).size(13.0).color(text_muted()));
                        });
                        ui.add_space(28.0);
                    } else {
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                ui.label(RichText::new(tr_ui("Settings")).size(22.0).strong().color(text_muted()));
                                ui.label(RichText::new(">").size(18.0).color(text_dim()));
                                ui.label(RichText::new(&page_title).size(22.0).strong().color(text_primary()));
                            });
                        });
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(format!(
                                "{} ({} • {} MB VRAM)  •  Daemon RAM: {:.1} MB",
                                hw.gpu_name, hw.encoder_backend, hw.vram_mb, state.snapshot.daemon_ram_mb
                            ))
                            .size(12.0)
                            .color(text_muted()),
                        );
                        ui.add_space(16.0);
                    }

                    if show_cat(
                    SettingsCategory::Clipping,
                    "clip length post clip tail replay buffer duration editor edit split mute",
                ) {
                    let lang = state.snapshot.config.language;
                    let buf_mb = state.snapshot.config.ring_buffer_budget_bytes() / (1024 * 1024);
                    let buf_hint = format!("~{buf_mb} MB RAM");
                    settings_section_header(
                        ui,
                        rewind::i18n::tr(lang, "Clipping"),
                        Some(&buf_hint),
                    );
                    settings_card(ui, |ui| {
                        settings_row(
                            ui,
                            UiIcon::Clock,
                            accent.color(),
                            "Clip Length",
                            "Instant replay buffer duration synced with the top command bar",
                            |ui| {
                                let resp = dropdown_pill(
                                    ui,
                                    state.snapshot.config.clip_length.settings_label(),
                                    None,
                                    None,
                                    state.active_popup == ActivePopup::SettingsClipLength,
                                    118.0,
                                );
                                if resp.clicked() {
                                    state.toggle_popup(ActivePopup::SettingsClipLength);
                                    pop.toggled_this_frame = true;
                                }
                                if state.active_popup == ActivePopup::SettingsClipLength {
                                    pop.anchor = Some(resp.rect);
                                }
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Clock,
                            text_muted(),
                            "Post-Clip Tail",
                            "Keep recording 5–15 seconds after pressing the clip hotkey",
                            |ui| {
                                let tail_label = match state.snapshot.config.clip_post_buffer_secs {
                                    0 => "Instant",
                                    5 => "5 seconds",
                                    10 => "10 seconds",
                                    15 => "15 seconds",
                                    _ => "Instant",
                                };
                                let resp = dropdown_pill(
                                    ui,
                                    tail_label,
                                    None,
                                    None,
                                    state.active_popup == ActivePopup::SettingsPostClipTail,
                                    118.0,
                                );
                                if resp.clicked() {
                                    state.toggle_popup(ActivePopup::SettingsPostClipTail);
                                    pop.toggled_this_frame = true;
                                }
                                if state.active_popup == ActivePopup::SettingsPostClipTail {
                                    pop.anchor = Some(resp.rect);
                                }
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Monitor,
                            accent.color(),
                            "Auto-Start Screen Capture on Launch",
                            "Automatically start desktop capture when Rewind starts (otherwise waits for a game or Desktop)",
                            |ui| {
                                if toggle_switch(
                                    ui,
                                    "autostart_cap_switch",
                                    &mut state.snapshot.config.auto_start_capture,
                                    accent.color(),
                                ) {
                                    cfg_changed = true;
                                }
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Play,
                            accent.color(),
                            "Auto-Switch to Game Capture",
                            "Automatically switch from Desktop capture to game capture when a game launches",
                            |ui| {
                                if toggle_switch(
                                    ui,
                                    "autoswitch_game_switch",
                                    &mut state.snapshot.config.auto_switch_to_game,
                                    accent.color(),
                                ) {
                                    cfg_changed = true;
                                }
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Edit,
                            accent.color(),
                            "Clip Editor",
                            "Show Edit mode in the clip player (split clips, cut segments, mute audio tracks)",
                            |ui| {
                                if is_medal_theme() {
                                    let mut always_on = true;
                                    ui.add_enabled_ui(false, |ui| {
                                        let _ = toggle_switch(
                                            ui,
                                            "clip_editor_enabled_switch",
                                            &mut always_on,
                                            accent.color(),
                                        );
                                    })
                                    .response
                                    .on_disabled_hover_text(tr_ui("Always enabled in Medal theme"));
                                } else if toggle_switch(
                                    ui,
                                    "clip_editor_enabled_switch",
                                    &mut state.snapshot.config.clip_editor_enabled,
                                    accent.color(),
                                ) {
                                    if !state.snapshot.config.clip_editor_enabled {
                                        state.modal_editor_open = false;
                                    }
                                    cfg_changed = true;
                                }
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Monitor,
                            accent.color(),
                            "Clip Aspect Ratio",
                            "Keep clips in their native aspect ratio or stretch them to 16:9 in the player",
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    for (is_stretch, label) in [(false, "Keep Original"), (true, "Stretch 16:9")] {
                                        let active = state.snapshot.config.stretch_clips_16_9 == is_stretch;
                                        let bg = if active {
                                            accent.soft_bg()
                                        } else {
                                            Color32::from_rgba_unmultiplied(255, 255, 255, 10)
                                        };
                                        let stroke_col = if active {
                                            accent.color()
                                        } else {
                                            border_col()
                                        };
                                        let txt_col = if active {
                                            accent.color()
                                        } else {
                                            text_muted()
                                        };
                                        let resp = ui.add(
                                            egui::Button::new(
                                                RichText::new(label)
                                                    .size(12.0)
                                                    .color(txt_col),
                                            )
                                            .fill(bg)
                                            .stroke(Stroke::new(1.0_f32, stroke_col))
                                            .rounding(Rounding::same(6.0))
                                            .min_size(Vec2::new(88.0, 26.0)),
                                        );
                                        if resp.clicked() && !active {
                                            state.snapshot.config.stretch_clips_16_9 = is_stretch;
                                            cfg_changed = true;
                                        }
                                    }
                                });
                            },
                        );

                        settings_divider(ui);

                        let voice_status = if !state.snapshot.config.voice_clip_enabled {
                            "Off · 0% overhead".to_owned()
                        } else {
                            state
                                .snapshot
                                .voice_trigger_status
                                .clone()
                                .unwrap_or_else(|| "Listening".to_owned())
                        };
                        settings_row(
                            ui,
                            UiIcon::Mic,
                            accent.color(),
                            rewind::i18n::tr(lang, "Voice Clip Trigger (\"Rewind, clip that\")"),
                            &format!(
                                "{} · {voice_status}",
                                match lang {
                                    rewind::config::AppLanguage::Deutsch => "Sag \"Rewind, clip das\" oder \"Rewind, clip that\"",
                                    rewind::config::AppLanguage::Greek => "Πείτε \"Rewind, κόψε το\" ή \"Rewind, clip that\"",
                                    rewind::config::AppLanguage::English => "Say \"Rewind, clip that\" or \"Rewind, clip it\"",
                                }
                            ),
                            |ui| {
                                if toggle_switch(
                                    ui,
                                    "voice_clip_switch",
                                    &mut state.snapshot.config.voice_clip_enabled,
                                    accent.color(),
                                ) {
                                    cfg_changed = true;
                                }
                            },
                        );
                    });

                    ui.add_space(18.0);
                }

                if show_cat(
                    SettingsCategory::Capture,
                    "resolution fps codec hevc av1 h264 bitrate cqp gop container encoder",
                ) {
                    let lang = state.snapshot.config.language;
                    settings_section_header(ui, rewind::i18n::tr(lang, "Capture & Quality"), None);
                    settings_card(ui, |ui| {
                        settings_row(
                            ui,
                            UiIcon::Monitor,
                            text_muted(),
                            "Resolution & Frame Rate",
                            "Synced live with the top bar quality selector",
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let res_resp = dropdown_pill(
                                        ui,
                                        state.snapshot.config.resolution.label(),
                                        None,
                                        None,
                                        state.active_popup == ActivePopup::SettingsResolution,
                                        80.0,
                                    );
                                    if res_resp.clicked() {
                                        state.toggle_popup(ActivePopup::SettingsResolution);
                                        pop.toggled_this_frame = true;
                                    }
                                    if state.active_popup == ActivePopup::SettingsResolution {
                                        pop.anchor = Some(res_resp.rect);
                                    }

                                    let fps_resp = dropdown_pill(
                                        ui,
                                        state.snapshot.config.fps.label(),
                                        None,
                                        None,
                                        state.active_popup == ActivePopup::SettingsFps,
                                        82.0,
                                    );
                                    if fps_resp.clicked() {
                                        state.toggle_popup(ActivePopup::SettingsFps);
                                        pop.toggled_this_frame = true;
                                    }
                                    if state.active_popup == ActivePopup::SettingsFps {
                                        pop.anchor = Some(fps_resp.rect);
                                    }
                                    encoder_load_badge(
                                        ui,
                                        state.snapshot.hardware.encode_budget_pixels_per_sec,
                                        &state.snapshot.config,
                                    );
                                });
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Codec,
                            text_muted(),
                            "Video Codec & Container",
                            "Zero-copy D3D11 hardware MFT encoding with 1–2s IDR GOP",
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let c_resp = dropdown_pill(
                                        ui,
                                        state.snapshot.config.codec.label(),
                                        None,
                                        None,
                                        state.active_popup == ActivePopup::SettingsCodec,
                                        124.0,
                                    );
                                    if c_resp.clicked() {
                                        state.toggle_popup(ActivePopup::SettingsCodec);
                                        pop.toggled_this_frame = true;
                                    }
                                    if state.active_popup == ActivePopup::SettingsCodec {
                                        pop.anchor = Some(c_resp.rect);
                                    }

                                    let ct_resp = dropdown_pill(
                                        ui,
                                        state.snapshot.config.container.label(),
                                        None,
                                        None,
                                        state.active_popup == ActivePopup::SettingsContainer,
                                        96.0,
                                    );
                                    if ct_resp.clicked() {
                                        state.toggle_popup(ActivePopup::SettingsContainer);
                                        pop.toggled_this_frame = true;
                                    }
                                    if state.active_popup == ActivePopup::SettingsContainer {
                                        pop.anchor = Some(ct_resp.rect);
                                    }
                                });
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Bitrate,
                            text_muted(),
                            "Hardware Encoder & Rate Control",
                            "CQP (~18–20) keeps fast motion sharp and static frames small",
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let enc_label = state.snapshot.config.encoder_preference.label();
                                    let enc_resp = dropdown_pill(
                                        ui,
                                        enc_label,
                                        None,
                                        None,
                                        state.active_popup == ActivePopup::SettingsEncoder,
                                        136.0,
                                    );
                                    if enc_resp.clicked() {
                                        state.toggle_popup(ActivePopup::SettingsEncoder);
                                        pop.toggled_this_frame = true;
                                    }
                                    if state.active_popup == ActivePopup::SettingsEncoder {
                                        pop.anchor = Some(enc_resp.rect);
                                    }

                                    let rc_resp = dropdown_pill(
                                        ui,
                                        state.snapshot.config.rate_control.label(),
                                        None,
                                        None,
                                        state.active_popup == ActivePopup::SettingsRateControl,
                                        118.0,
                                    );
                                    if rc_resp.clicked() {
                                        state.toggle_popup(ActivePopup::SettingsRateControl);
                                        pop.toggled_this_frame = true;
                                    }
                                    if state.active_popup == ActivePopup::SettingsRateControl {
                                        pop.anchor = Some(rc_resp.rect);
                                    }
                                });
                            },
                        );

                        settings_divider(ui);

                        let est_mb = state.snapshot.config.estimated_clip_mb();
                        let rc = state.snapshot.config.rate_control;
                        let anim_t = ui.ctx().animate_bool_with_time(
                            Id::new("rate_ctrl_cbr_anim"),
                            rc == RateControl::Cbr,
                            0.22,
                        );
                        let show_cbr = anim_t >= 0.5;
                        let alpha = if show_cbr {
                            (anim_t - 0.5) * 2.0
                        } else {
                            (0.5 - anim_t) * 2.0
                        }
                        .clamp(0.0, 1.0);
                        let slide_y = (1.0 - alpha) * 8.0;
                        let right_lbl = if show_cbr {
                            format!("{} Mbps", state.snapshot.config.bitrate_mbps)
                        } else {
                            format!("CQP {}", state.snapshot.config.cqp_qp)
                        };

                        ui.scope(|ui| {
                            ui.multiply_opacity(alpha);
                            if slide_y > 0.1 {
                                ui.add_space(slide_y);
                            }
                            settings_row(
                                ui,
                                UiIcon::Bitrate,
                                text_muted(),
                                if show_cbr { "Video Bitrate (CBR)" } else { "CQP Quality Target" },
                                if show_cbr {
                                    "Constant target bitrate for CBR streams"
                                } else {
                                    "Lower QP means higher visual fidelity (~18–20 recommended)"
                                },
                                |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        ui.label(
                                            RichText::new(right_lbl)
                                                .size(13.0)
                                                .strong()
                                                .color(text_primary()),
                                        );
                                        let badge_txt = if show_cbr {
                                            format!("~{} MB / clip", est_mb)
                                        } else {
                                            format!("~{} MB (motion)", est_mb)
                                        };
                                        let (b_rect, b_resp) = ui.allocate_exact_size(
                                            Vec2::new(if show_cbr { 88.0 } else { 112.0 }, 22.0),
                                            Sense::hover(),
                                        );
                                        ui.painter().rect_filled(
                                            b_rect,
                                            Rounding::same(5.0),
                                            accent.soft_bg(),
                                        );
                                        ui.painter().rect_stroke(
                                            b_rect,
                                            Rounding::same(5.0),
                                            Stroke::new(1.0_f32, accent.color()),
                                        );
                                        ui.painter().text(
                                            b_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            badge_txt,
                                            FontId::proportional(11.0),
                                            accent.color(),
                                        );
                                        if !show_cbr {
                                            let _ = b_resp.on_hover_text(tr_ui(
                                                "Estimated for active game motion. Static desktop scenes compress much smaller under CQP.",
                                            ));
                                        }
                                    });
                                },
                            );
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                ui.add_space(44.0);
                                let w = ui.available_width();
                                ui.allocate_ui(Vec2::new(w, 20.0), |ui| {
                                    if show_cbr {
                                        let mut br = state.snapshot.config.bitrate_mbps as f32;
                                        if custom_slider(ui, "bitrate_slider", &mut br, 10.0, 80.0, accent.color()) {
                                            state.snapshot.config.bitrate_mbps = br.round() as u32;
                                            cfg_changed = true;
                                        }
                                    } else {
                                        let mut qp = state.snapshot.config.cqp_qp as f32;
                                        if custom_slider(ui, "cqp_slider", &mut qp, 14.0, 28.0, accent.color()) {
                                            state.snapshot.config.cqp_qp = qp.round() as u32;
                                            cfg_changed = true;
                                        }
                                    }
                                });
                            });
                        });
                        ui.add_space(6.0);

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Codec,
                            accent.color(),
                            "Capture Sharpening (Experimental)",
                            "Lightweight GPU CAS sharpening on recorded frames (~0.1 ms)",
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    for lvl in rewind::config::SharpenLevel::ALL {
                                        let active =
                                            state.snapshot.config.capture_sharpen == lvl;
                                        let bg = if active {
                                            accent.soft_bg()
                                        } else {
                                            Color32::from_rgba_unmultiplied(255, 255, 255, 10)
                                        };
                                        let stroke_col = if active {
                                            accent.color()
                                        } else {
                                            border_col()
                                        };
                                        let txt_col = if active {
                                            accent.color()
                                        } else {
                                            text_muted()
                                        };
                                        let resp = ui.add(
                                            egui::Button::new(
                                                RichText::new(lvl.label())
                                                    .size(12.0)
                                                    .color(txt_col),
                                            )
                                            .fill(bg)
                                            .stroke(Stroke::new(1.0_f32, stroke_col))
                                            .rounding(Rounding::same(6.0))
                                            .min_size(Vec2::new(56.0, 26.0)),
                                        );
                                        if resp.clicked() && !active {
                                            state.snapshot.config.capture_sharpen = lvl;
                                            cfg_changed = true;
                                        }
                                    }
                                });
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Codec,
                            accent.color(),
                            "Low-End / Eco Mode",
                            "Auto-scales playback & pauses heavy UI effects on weak GPUs or battery",
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    for mode in rewind::config::EcoMode::ALL {
                                        let active = state.snapshot.config.eco_mode == mode;
                                        let bg = if active {
                                            accent.soft_bg()
                                        } else {
                                            Color32::from_rgba_unmultiplied(255, 255, 255, 10)
                                        };
                                        let stroke_col = if active {
                                            accent.color()
                                        } else {
                                            border_col()
                                        };
                                        let txt_col = if active {
                                            accent.color()
                                        } else {
                                            text_muted()
                                        };
                                        let resp = ui.add(
                                            egui::Button::new(
                                                RichText::new(mode.label())
                                                    .size(12.0)
                                                    .color(txt_col),
                                            )
                                            .fill(bg)
                                            .stroke(Stroke::new(1.0_f32, stroke_col))
                                            .rounding(Rounding::same(6.0))
                                            .min_size(Vec2::new(56.0, 26.0)),
                                        );
                                        if resp.clicked() && !active {
                                            state.snapshot.config.eco_mode = mode;
                                            cfg_changed = true;
                                        }
                                    }
                                });
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Monitor,
                            accent.color(),
                            "VSync / Refresh Rate",
                            "Live UI frame rate matched against your active monitor refresh rate",
                            |ui| {
                                let fps_id = Id::new("ui_vsync_fps_meter");
                                let (_, _, ui_fps, cached_hz, _) = ui.ctx().data(|d| {
                                    d.get_temp::<(f64, u32, f32, u32, bool)>(fps_id)
                                        .unwrap_or((now_secs, 0, 0.0, 0, false))
                                });
                                let vfps_id = Id::new("ui_player_fps_meter");
                                let (_, _, vid_fps) = ui.ctx().data(|d| {
                                    d.get_temp::<(f64, u32, f32)>(vfps_id)
                                        .unwrap_or((now_secs, 0, 0.0))
                                });
                                let hz = if cached_hz > 0 {
                                    cached_hz
                                } else {
                                    rewind::win_ffi::display_refresh_hz()
                                };
                                let locked = ui_fps >= (hz as f32 * 0.88);
                                let lbl = if ui_fps <= 0.1 {
                                    format!("{hz} Hz  •  Measuring...")
                                } else if vid_fps > 0.5 {
                                    format!("{hz} Hz  •  UI {:.0} fps  •  Video {:.0} fps", ui_fps, vid_fps)
                                } else if locked {
                                    format!("{hz} Hz  •  {:.0} fps (VSync)", ui_fps)
                                } else {
                                    format!("{hz} Hz  •  {:.0} fps", ui_fps)
                                };
                                let col = if ui_fps <= 0.1 {
                                    text_muted()
                                } else if locked {
                                    Color32::from_rgb(52, 211, 153)
                                } else {
                                    Color32::from_rgb(226, 178, 96)
                                };
                                ui.label(RichText::new(lbl).size(12.0).strong().color(col));
                            },
                        );
                    });

                    ui.add_space(18.0);
                }

                if show_cat(
                    SettingsCategory::System,
                    "startup windows auto capture replay close tray onboarding tour language locale",
                ) {
                    let lang = state.snapshot.config.language;
                    settings_section_header(ui, tr_sys(lang, "System & Startup"), None);
                    settings_card(ui, |ui| {
                        settings_row(
                            ui,
                            UiIcon::Gear,
                            accent.color(),
                            tr_sys(lang, "Language"),
                            tr_sys(lang, "Choose display language for Rewind"),
                            |ui| {
                                let resp = dropdown_pill(
                                    ui,
                                    lang.label(),
                                    None,
                                    None,
                                    state.active_popup == ActivePopup::SettingsLanguage,
                                    184.0,
                                );
                                if resp.clicked() {
                                    state.toggle_popup(ActivePopup::SettingsLanguage);
                                    pop.toggled_this_frame = true;
                                }
                                if state.active_popup == ActivePopup::SettingsLanguage {
                                    pop.anchor = Some(resp.rect);
                                }
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Gear,
                            accent.color(),
                            tr_sys(lang, "Start with Windows"),
                            "Launch Rewind capture daemon automatically when Windows starts",
                            |ui| {
                                if toggle_switch(
                                    ui,
                                    "start_with_windows_switch",
                                    &mut state.snapshot.config.start_with_windows,
                                    accent.color(),
                                ) {
                                    cfg_changed = true;
                                }
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Monitor,
                            text_muted(),
                            tr_sys(lang, "Close UI on Game Launch"),
                            "Automatically close the Rewind window when a game starts and reopen it after you exit the game",
                            |ui| {
                                if toggle_switch(
                                    ui,
                                    "close_ui_on_game_switch",
                                    &mut state.snapshot.config.close_ui_on_game_launch,
                                    accent.color(),
                                ) {
                                    cfg_changed = true;
                                }
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Play,
                            accent.color(),
                            tr_sys(lang, "Welcome & Quick Tour"),
                            "Replay the first-run setup questions and interactive feature tour",
                            |ui| {
                                let (br, bresp) = ui.allocate_exact_size(
                                    Vec2::new(112.0, 28.0),
                                    Sense::click(),
                                );
                                let hov = bresp.hovered();
                                ui.painter().rect_filled(
                                    br,
                                    Rounding::same(8.0),
                                    if hov { card_hover() } else { pill_bg() },
                                );
                                ui.painter().rect_stroke(
                                    br,
                                    Rounding::same(8.0),
                                    Stroke::new(1.0_f32, border_col()),
                                );
                                ui.painter().text(
                                    br.center(),
                                    egui::Align2::CENTER_CENTER,
                                    tr_sys(lang, "Replay Tour"),
                                    FontId::proportional(12.0),
                                    text_primary(),
                                );
                                if bresp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    state.force_onboarding_preview = true;
                                    state.onboarding_step = 0;
                                    state.tour_step = None;
                                    state.active_tab = NavTab::Home;
                                }
                            },
                        );
                    });

                    ui.add_space(18.0);
                }

                if show_cat(
                    SettingsCategory::Discord,
                    "discord rich presence activity status profile",
                ) {
                    settings_section_header(ui, tr_ui("Discord Rich Presence"), None);
                    settings_card(ui, |ui| {
                        settings_row(
                            ui,
                            UiIcon::Codec,
                            Color32::from_rgb(88, 101, 242),
                            "Show Activity on Discord",
                            "Displays active game and Instant Replay status on your Discord profile",
                            |ui| {
                                if toggle_switch(
                                    ui,
                                    "discord_rpc_switch",
                                    &mut state.snapshot.config.discord_rich_presence,
                                    accent.color(),
                                ) {
                                    cfg_changed = true;
                                }
                            },
                        );
                    });

                    ui.add_space(18.0);
                }

                if show_cat(
                    SettingsCategory::Games,
                    "game detection custom ignored exe executable",
                ) {
                    if !query.is_empty() {
                        settings_section_header(
                            ui,
                            "Game Detection",
                            Some("Window-only matching; never inspects game processes or memory"),
                        );
                    } else {
                        ui.label(
                            RichText::new(tr_ui(
                                "Window-only matching; never inspects game processes or memory",
                            ))
                            .size(12.0)
                            .color(text_muted()),
                        );
                        ui.add_space(10.0);
                    }
                    settings_card(ui, |ui| {
                        let mut add_custom: Option<String> = None;
                        let mut remove_custom: Option<usize> = None;
                        if render_exe_list_block(
                            ui,
                            "Recognized Game Executables",
                            "Always treat windows matching these .exe or game names as capturable games",
                            "Game.exe or title...",
                            "Add",
                            &mut state.custom_game_input,
                            &state.snapshot.config.custom_games,
                            accent,
                            ActivePopup::SettingsCustomGameApp,
                            &mut state.active_popup,
                            &mut pop.anchor,
                            &mut pop.toggled_this_frame,
                            &mut state.running_window_apps,
                            &mut add_custom,
                            &mut remove_custom,
                        ) {
                            cfg_changed = true;
                        }
                        if let Some(raw) = add_custom {
                            let entry = normalize_game_entry(&raw);
                            if !entry.is_empty() {
                                state
                                    .snapshot
                                    .config
                                    .ignored_games
                                    .retain(|x| !x.eq_ignore_ascii_case(&entry));
                                if !state
                                    .snapshot
                                    .config
                                    .custom_games
                                    .iter()
                                    .any(|x| x.eq_ignore_ascii_case(&entry))
                                {
                                    state.snapshot.config.custom_games.push(entry);
                                    cfg_changed = true;
                                }
                            }
                        }
                        if let Some(idx) = remove_custom {
                            if idx < state.snapshot.config.custom_games.len() {
                                state.snapshot.config.custom_games.remove(idx);
                                cfg_changed = true;
                            }
                        }

                        settings_divider(ui);

                        let mut add_ignored: Option<String> = None;
                        let mut remove_ignored: Option<usize> = None;
                        if render_exe_list_block(
                            ui,
                            "Ignored Executables & Apps",
                            "Exclude false-positive windows (e.g. Yapfast.exe) from Auto game detection",
                            "App.exe (e.g. Yapfast.exe)...",
                            "Ignore",
                            &mut state.ignored_game_input,
                            &state.snapshot.config.ignored_games,
                            accent,
                            ActivePopup::SettingsIgnoredGameApp,
                            &mut state.active_popup,
                            &mut pop.anchor,
                            &mut pop.toggled_this_frame,
                            &mut state.running_window_apps,
                            &mut add_ignored,
                            &mut remove_ignored,
                        ) {
                            cfg_changed = true;
                        }
                        if let Some(raw) = add_ignored {
                            let entry = normalize_game_entry(&raw);
                            if !entry.is_empty() {
                                state
                                    .snapshot
                                    .config
                                    .custom_games
                                    .retain(|x| !x.eq_ignore_ascii_case(&entry));
                                if !state
                                    .snapshot
                                    .config
                                    .ignored_games
                                    .iter()
                                    .any(|x| x.eq_ignore_ascii_case(&entry))
                                {
                                    state.snapshot.config.ignored_games.push(entry);
                                    cfg_changed = true;
                                }
                            }
                        }
                        if let Some(idx) = remove_ignored {
                            if idx < state.snapshot.config.ignored_games.len() {
                                state.snapshot.config.ignored_games.remove(idx);
                                cfg_changed = true;
                            }
                        }
                    });

                    ui.add_space(18.0);
                }

                if show_cat(
                    SettingsCategory::Audio,
                    "audio speaker microphone mic volume tracks device",
                ) {
                    let lang = state.snapshot.config.language;
                    settings_section_header(ui, rewind::i18n::tr(lang, "Audio"), None);
                    settings_card(ui, |ui| {
                        let out_dev = state.snapshot.config.game_audio_device.clone();
                        settings_row(
                            ui,
                            UiIcon::Speaker,
                            accent.color(),
                            "Game Audio (System Loopback)",
                            "Captures default system audio without touching any game process",
                            |ui| {
                                let resp = dropdown_pill(
                                    ui,
                                    &truncate_text(&out_dev, 24),
                                    None,
                                    None,
                                    state.active_popup == ActivePopup::SettingsGameAudio,
                                    198.0,
                                );
                                if resp.clicked() {
                                    state.toggle_popup(ActivePopup::SettingsGameAudio);
                                    pop.toggled_this_frame = true;
                                }
                                if state.active_popup == ActivePopup::SettingsGameAudio {
                                    pop.anchor = Some(resp.rect);
                                }
                            },
                        );
                        ui.add_space(6.0);
                        if volume_row(
                            ui,
                            "game_vol_slider",
                            &mut state.snapshot.config.game_audio_volume,
                            accent.color(),
                        ) {
                            cfg_changed = true;
                        }

                        settings_divider(ui);

                        let mic_dev = state.snapshot.config.mic_device.clone();
                        settings_row(
                            ui,
                            UiIcon::Mic,
                            text_muted(),
                            "Microphone Device",
                            "Input microphone recorded on independent track",
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    let resp = dropdown_pill(
                                        ui,
                                        &truncate_text(&mic_dev, 22),
                                        None,
                                        None,
                                        state.active_popup == ActivePopup::SettingsMicDevice,
                                        184.0,
                                    );
                                    if resp.clicked() {
                                        state.toggle_popup(ActivePopup::SettingsMicDevice);
                                        pop.toggled_this_frame = true;
                                    }
                                    if state.active_popup == ActivePopup::SettingsMicDevice {
                                        pop.anchor = Some(resp.rect);
                                    }

                                    if toggle_switch(
                                        ui,
                                        "mic_switch",
                                        &mut state.snapshot.config.mic_enabled,
                                        accent.color(),
                                    ) {
                                        cfg_changed = true;
                                    }
                                });
                            },
                        );
                        ui.add_space(6.0);
                        ui.add_enabled_ui(state.snapshot.config.mic_enabled, |ui| {
                            if volume_row(
                                ui,
                                "mic_vol_slider",
                                &mut state.snapshot.config.mic_volume,
                                accent.color(),
                            ) {
                                cfg_changed = true;
                            }
                        });

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::AudioTracks,
                            text_muted(),
                            tr_ui("Separate Audio Tracks"),
                            tr_ui("Rewind Mix + isolated Game, Voice, Music, and Microphone tracks"),
                            |ui| {
                                if toggle_switch(
                                    ui,
                                    "tracks_switch",
                                    &mut state.snapshot.config.separate_audio_tracks,
                                    accent.color(),
                                ) {
                                    if !state.snapshot.config.separate_audio_tracks
                                        && matches!(
                                            state.active_popup,
                                            ActivePopup::SettingsVoiceApp
                                                | ActivePopup::SettingsMusicApp
                                        )
                                    {
                                        state.active_popup = ActivePopup::None;
                                    }
                                    cfg_changed = true;
                                }
                            },
                        );

                        let multi_anim = ui.ctx().animate_bool_with_time(
                            egui::Id::new("multi_track_subrows_anim"),
                            state.snapshot.config.separate_audio_tracks,
                            0.22,
                        );
                        if multi_anim > 0.005 {
                            let ease = 1.0 - (1.0 - multi_anim).powi(3);
                            let h_id = egui::Id::new("multi_track_subrows_h");
                            let mut render_subrows = |ui: &mut egui::Ui| {
                                settings_divider(ui);

                                let voice_app = if state.snapshot.config.voice_comms_app.trim().is_empty()
                                    || state.snapshot.config.voice_comms_app.eq_ignore_ascii_case("None")
                                {
                                    "None".to_owned()
                                } else {
                                    state.snapshot.config.voice_comms_app.clone()
                                };
                                settings_row(
                                    ui,
                                    UiIcon::Speaker,
                                    text_muted(),
                                    "Voice / Comms Track",
                                    "Isolate Discord or comms app onto Track 3 (excluded from Game Audio)",
                                    |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 10.0;
                                            let resp = dropdown_pill(
                                                ui,
                                                &truncate_text(&voice_app, 22),
                                                None,
                                                None,
                                                state.active_popup == ActivePopup::SettingsVoiceApp,
                                                184.0,
                                            );
                                            if resp.clicked() {
                                                state.toggle_popup(ActivePopup::SettingsVoiceApp);
                                                pop.toggled_this_frame = true;
                                            }
                                            if state.active_popup == ActivePopup::SettingsVoiceApp {
                                                pop.anchor = Some(resp.rect);
                                            }

                                            if toggle_switch(
                                                ui,
                                                "voice_track_switch",
                                                &mut state.snapshot.config.voice_track_enabled,
                                                accent.color(),
                                            ) {
                                                cfg_changed = true;
                                            }
                                        });
                                    },
                                );
                                ui.add_space(6.0);
                                ui.add_enabled_ui(state.snapshot.config.voice_track_enabled, |ui| {
                                    if volume_row(
                                        ui,
                                        "voice_vol_slider",
                                        &mut state.snapshot.config.voice_audio_volume,
                                        accent.color(),
                                    ) {
                                        cfg_changed = true;
                                    }
                                });

                                settings_divider(ui);

                                let music_label = if state.snapshot.config.music_app.trim().is_empty()
                                    || state.snapshot.config.music_app.eq_ignore_ascii_case("None")
                                {
                                    "None".to_owned()
                                } else {
                                    state.snapshot.config.music_app.clone()
                                };
                                settings_row(
                                    ui,
                                    UiIcon::Speaker,
                                    accent.color(),
                                    "Music / Media Track",
                                    "Isolate music or browser onto Track 4 (excluded from Game Audio)",
                                    |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 10.0;
                                            let resp = dropdown_pill(
                                                ui,
                                                &truncate_text(&music_label, 22),
                                                None,
                                                None,
                                                state.active_popup == ActivePopup::SettingsMusicApp,
                                                184.0,
                                            );
                                            if resp.clicked() {
                                                state.toggle_popup(ActivePopup::SettingsMusicApp);
                                                pop.toggled_this_frame = true;
                                            }
                                            if state.active_popup == ActivePopup::SettingsMusicApp {
                                                pop.anchor = Some(resp.rect);
                                            }
                                            if toggle_switch(
                                                ui,
                                                "music_track_switch",
                                                &mut state.snapshot.config.music_track_enabled,
                                                accent.color(),
                                            ) {
                                                cfg_changed = true;
                                            }
                                        });
                                    },
                                );
                                ui.add_space(6.0);
                                ui.add_enabled_ui(state.snapshot.config.music_track_enabled, |ui| {
                                    if volume_row(
                                        ui,
                                        "music_vol_slider",
                                        &mut state.snapshot.config.music_audio_volume,
                                        accent.color(),
                                    ) {
                                        cfg_changed = true;
                                    }
                                });
                            };

                            if multi_anim >= 0.999 {
                                let ir = ui.vertical(|ui| {
                                    render_subrows(ui);
                                });
                                ui.ctx()
                                    .data_mut(|d| d.insert_temp(h_id, ir.response.rect.height()));
                            } else {
                                let full_h =
                                    ui.ctx().data(|d| d.get_temp::<f32>(h_id)).unwrap_or(204.0);
                                let cur_h = (full_h * ease).max(1.0);
                                let avail_w = ui.available_width();
                                let (anim_rect, _) =
                                    ui.allocate_exact_size(Vec2::new(avail_w, cur_h), Sense::hover());
                                ui.allocate_new_ui(
                                    egui::UiBuilder::new().max_rect(anim_rect),
                                    |ui| {
                                        ui.set_clip_rect(anim_rect);
                                        ui.set_opacity(ease);
                                        ui.vertical(|ui| {
                                            render_subrows(ui);
                                        });
                                    },
                                );
                            }
                        }
                        settings_divider(ui);
                        settings_row(
                            ui,
                            UiIcon::Folder,
                            text_muted(),
                            "Audio Diagnostics Log",
                            "Logs WASAPI endpoints, formats, and packet stats to audio_diag.log",
                            |ui| {
                                let (b_rect, b_resp) =
                                    ui.allocate_exact_size(Vec2::new(112.0, 28.0), Sense::click());
                                paint_swept_pill_box(ui.painter(), b_rect, 6.0, b_resp.hovered(), false);
                                ui.painter().text(
                                    b_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "Open Audio Log",
                                    FontId::proportional(12.0),
                                    text_primary(),
                                );
                                if b_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    let log_p = rewind::audio::audio_diag_log_path();
                                    if !log_p.exists() {
                                        rewind::audio::log_audio_diag("audio_diag.log opened from Settings");
                                    }
                                    rewind::win_ffi::reveal_in_explorer(&log_p.to_string_lossy());
                                }
                            },
                        );
                    });

                    ui.add_space(18.0);
                }

                if show_cat(
                    SettingsCategory::Hotkeys,
                    "hotkeys keybind save clip mic toggle bookmark",
                ) {
                    settings_section_header(
                        ui,
                        "Hotkeys",
                        Some("Click a keycap to rebind  •  Esc to disable"),
                    );
                    settings_card(ui, |ui| {
                        hotkey_row(
                            ui,
                            "Save Clip",
                            "Snapshot ring buffer to lossless MP4/MKV immediately",
                            &state.snapshot.config.hotkey_save_clip,
                            state.rebind_target == RebindTarget::SaveClip,
                            accent.color(),
                            || state.rebind_target = RebindTarget::SaveClip,
                        );
                        settings_divider(ui);
                        hotkey_row(
                            ui,
                            "Toggle Microphone",
                            "Mute or unmute microphone recording globally",
                            &state.snapshot.config.hotkey_toggle_mic,
                            state.rebind_target == RebindTarget::ToggleMic,
                            accent.color(),
                            || state.rebind_target = RebindTarget::ToggleMic,
                        );
                        settings_divider(ui);
                        hotkey_row(
                            ui,
                            "Add Bookmark",
                            "Place a highlight timestamp in active buffer",
                            &state.snapshot.config.hotkey_add_bookmark,
                            state.rebind_target == RebindTarget::AddBookmark,
                            accent.color(),
                            || state.rebind_target = RebindTarget::AddBookmark,
                        );
                        settings_divider(ui);
                        hotkey_row(
                            ui,
                            "Toggle Recording",
                            "Start or stop continuous manual game/screen recording",
                            &state.snapshot.config.hotkey_toggle_recording,
                            state.rebind_target == RebindTarget::ToggleRecording,
                            accent.color(),
                            || state.rebind_target = RebindTarget::ToggleRecording,
                        );
                        settings_divider(ui);
                        hotkey_row(
                            ui,
                            "Toggle Instant Replay",
                            "Turn instant replay buffer on or off",
                            &state.snapshot.config.hotkey_toggle_replay,
                            state.rebind_target == RebindTarget::ToggleReplay,
                            accent.color(),
                            || state.rebind_target = RebindTarget::ToggleReplay,
                        );
                    });

                    ui.add_space(18.0);
                }

                if show_cat(
                    SettingsCategory::Storage,
                    "storage clips folder disk quota delete",
                ) {
                    let lang = state.snapshot.config.language;
                    settings_section_header(ui, rewind::i18n::tr(lang, "Storage"), None);
                    settings_card(ui, |ui| {
                        let clips_dir = state.snapshot.config.clips_folder.clone();
                        settings_row(
                            ui,
                            UiIcon::Folder,
                            Color32::from_rgb(234, 179, 8),
                            "Clips Folder",
                            &clips_dir,
                            |ui| {
                                let (b_rect, b_resp) =
                                    ui.allocate_exact_size(Vec2::new(72.0, 28.0), Sense::click());
                                ui.painter().rect_filled(
                                    b_rect,
                                    Rounding::same(6.0),
                                    if b_resp.hovered() { card_hover() } else { pill_bg() },
                                );
                                ui.painter().rect_stroke(
                                    b_rect,
                                    Rounding::same(6.0),
                                    Stroke::new(1.0_f32, border_col()),
                                );
                                ui.painter().text(
                                    b_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    tr_ui("Browse"),
                                    FontId::proportional(12.0),
                                    text_primary(),
                                );
                                if b_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    state.dispatch_ipc(IpcRequest::PickFolder, now_secs);
                                }
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Play,
                            accent.color(),
                            "Import from Another Clipper",
                            "Detect Medal, ShadowPlay, OBS, SteelSeries, Outplayed, or Xbox Game Bar clips",
                            |ui| {
                                let (b_rect, b_resp) =
                                    ui.allocate_exact_size(Vec2::new(104.0, 28.0), Sense::click());
                                ui.painter().rect_filled(
                                    b_rect,
                                    Rounding::same(6.0),
                                    if b_resp.hovered() { card_hover() } else { pill_bg() },
                                );
                                ui.painter().rect_stroke(
                                    b_rect,
                                    Rounding::same(6.0),
                                    Stroke::new(1.0_f32, border_col()),
                                );
                                ui.painter().text(
                                    b_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    tr_ui("Scan & Import"),
                                    FontId::proportional(12.0),
                                    text_primary(),
                                );
                                if b_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    state.show_import_modal = true;
                                    state.external_scan_done = false;
                                    state.send_async(IpcRequest::ScanExternalClips);
                                }
                            },
                        );

                        settings_divider(ui);

                        let is_unlimited = state.snapshot.config.max_storage_gb == 0;
                        let sub_storage = if is_unlimited {
                            format!("{:.2} GB • {}", state.used_storage_gb(), tr_ui("Unlimited"))
                        } else {
                            format!(
                                "{:.2} GB {} {} GB",
                                state.used_storage_gb(),
                                tr_ui("used of"),
                                state.snapshot.config.max_storage_gb
                            )
                        };
                        let limit_lbl = if is_unlimited {
                            tr_ui("Unlimited").to_owned()
                        } else {
                            format!("{} GB", state.snapshot.config.max_storage_gb)
                        };
                        settings_row(
                            ui,
                            UiIcon::Database,
                            accent.color(),
                            "Maximum Storage Limit",
                            &sub_storage,
                            |ui| {
                                ui.label(
                                    RichText::new(limit_lbl)
                                        .size(13.0)
                                        .strong()
                                        .color(accent.color()),
                                );
                            },
                        );
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.add_space(44.0);
                            let w = ui.available_width();
                            ui.allocate_ui_with_layout(
                                Vec2::new(w, 0.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.spacing_mut().item_spacing.y = 4.0;
                                    let mut limit_f = if is_unlimited {
                                        510.0
                                    } else {
                                        (state.snapshot.config.max_storage_gb as f32)
                                            .clamp(50.0, 500.0)
                                    };
                                    if custom_slider(
                                        ui,
                                        "storage_limit_slider",
                                        &mut limit_f,
                                        50.0,
                                        510.0,
                                        accent.color(),
                                    ) {
                                        let snapped = ((limit_f / 10.0).round() as u32) * 10;
                                        state.snapshot.config.max_storage_gb = if snapped >= 510 {
                                            0
                                        } else {
                                            snapped.clamp(50, 500)
                                        };
                                        cfg_changed = true;
                                    }
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new("50 GB").size(11.0).color(text_dim()),
                                        );
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                let (inf_rect, inf_resp) = ui.allocate_exact_size(
                                                    Vec2::new(20.0, 12.0),
                                                    Sense::hover(),
                                                );
                                                let inf_col = if is_unlimited {
                                                    accent.color()
                                                } else {
                                                    text_dim()
                                                };
                                                let cx = inf_rect.center().x;
                                                let cy = inf_rect.center().y;
                                                let rx = 4.2_f32;
                                                let ry = 3.2_f32;
                                                let mut pts = Vec::with_capacity(33);
                                                for i in 0..=32 {
                                                    let t =
                                                        (i as f32 / 32.0) * std::f32::consts::TAU;
                                                    let denom = 1.0 + t.sin().powi(2);
                                                    let x = (rx * 1.85 * t.cos()) / denom;
                                                    let y = (ry * 1.9 * t.sin() * t.cos()) / denom;
                                                    pts.push(Pos2::new(cx + x, cy + y));
                                                }
                                                ui.painter().add(Shape::line(
                                                    pts,
                                                    Stroke::new(1.5_f32, inf_col),
                                                ));
                                                let _ = inf_resp.on_hover_text(tr_ui("Unlimited"));
                                            },
                                        );
                                    });
                                },
                            );
                        });

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Trash,
                            text_muted(),
                            "Auto-Delete Oldest Clips",
                            "Automatically free space when reaching quota (Favorites are protected)",
                            |ui| {
                                if toggle_switch(
                                    ui,
                                    "autodel_switch",
                                    &mut state.snapshot.config.auto_delete_oldest,
                                    accent.color(),
                                ) {
                                    cfg_changed = true;
                                }
                            },
                        );
                    });

                    ui.add_space(18.0);
                }

                if show_cat(
                    SettingsCategory::Personalization,
                    "personalization profile name avatar pfp theme accent color background blur brightness steamgriddb",
                ) {
                    let lang = state.snapshot.config.language;
                    settings_section_header(ui, rewind::i18n::tr(lang, "Personalization"), None);
                    settings_card(ui, |ui| {
                        ui.horizontal(|ui| {
                            let text_w = (ui.available_width() - 230.0).max(160.0);
                            ui.allocate_ui_with_layout(
                                Vec2::new(text_w, 34.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.spacing_mut().item_spacing.y = 1.0;
                                    ui.label(
                                        RichText::new(tr_ui("Interface Theme"))
                                            .size(13.0)
                                            .strong()
                                            .color(text_primary()),
                                    );
                                    ui.label(
                                        RichText::new(tr_ui(
                                            "Switch between Rewind and Medal instantly.",
                                        ))
                                        .size(12.0)
                                        .color(text_muted()),
                                    );
                                },
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let (seg_rect, _) =
                                    ui.allocate_exact_size(Vec2::new(206.0, 32.0), Sense::hover());
                                ui.painter().rect_filled(seg_rect, Rounding::same(8.0), pill_bg());
                                ui.painter().rect_stroke(
                                    seg_rect,
                                    Rounding::same(8.0),
                                    Stroke::new(1.0_f32, border_col()),
                                );
                                let pad = 3.0;
                                let seg_w = (seg_rect.width() - pad * 3.0) * 0.5;
                                for (idx, theme) in UiTheme::ALL.iter().enumerate() {
                                    let r = Rect::from_min_size(
                                        Pos2::new(
                                            seg_rect.left() + pad + idx as f32 * (seg_w + pad),
                                            seg_rect.top() + pad,
                                        ),
                                        Vec2::new(seg_w, seg_rect.height() - pad * 2.0),
                                    );
                                    let selected = state.snapshot.config.ui_theme == *theme;
                                    let resp = ui.interact(
                                        r,
                                        Id::new(("ui_theme_opt", idx)),
                                        Sense::click(),
                                    );
                                    if selected {
                                        ui.painter().rect_filled(
                                            r,
                                            Rounding::same(6.0),
                                            track_bg(),
                                        );
                                        ui.painter().rect_stroke(
                                            r,
                                            Rounding::same(6.0),
                                            Stroke::new(1.0_f32, border_bright()),
                                        );
                                    } else if resp.hovered() {
                                        ui.painter().rect_filled(
                                            r,
                                            Rounding::same(6.0),
                                            card_hover(),
                                        );
                                    }
                                    ui.painter().text(
                                        r.center(),
                                        egui::Align2::CENTER_CENTER,
                                        tr_ui(theme.label()),
                                        FontId::proportional(12.0),
                                        if selected { text_primary() } else { text_muted() },
                                    );
                                    if resp
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                        && !selected
                                    {
                                        state.snapshot.config.ui_theme = *theme;
                                        state.push_config_update(now_secs);
                                        ui.ctx().request_repaint();
                                    }
                                }
                            });
                        });
                    });
                    ui.add_space(if is_medal_theme() { 16.0 } else { 10.0 });
                    settings_card(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (av_r, av_click) =
                                ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
                            paint_user_avatar(
                                ui.painter(),
                                av_r,
                                state.profile_avatar_texture.as_ref(),
                                accent.color(),
                                av_click.hovered(),
                            );
                            if av_click
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(tr_ui("Change profile picture"))
                                .clicked()
                            {
                                if let Some(chosen) = pick_image_file_dialog() {
                                    state.snapshot.config.profile_avatar_path = chosen;
                                    cfg_changed = true;
                                }
                            }
                            ui.add_space(10.0);
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(tr_ui("Profile Picture"))
                                        .size(13.0)
                                        .strong()
                                        .color(text_primary()),
                                );
                                let pfp_sub = if state.snapshot.config.profile_avatar_path.trim().is_empty() {
                                    tr_ui("Using default user icon").to_owned()
                                } else {
                                    truncate_text(state.snapshot.config.profile_avatar_path.trim(), 46)
                                };
                                ui.label(RichText::new(pfp_sub).size(12.0).color(text_muted()));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let medal = is_medal_theme();
                                let (c_rect, c_resp) =
                                    ui.allocate_exact_size(Vec2::new(112.0, 30.0), Sense::click());
                                let c_fill = if medal {
                                    if c_resp.hovered() { card_hover() } else { pill_bg() }
                                } else if c_resp.hovered() {
                                    Color32::from_rgb(39, 39, 42)
                                } else {
                                    Color32::from_rgb(24, 24, 27)
                                };
                                ui.painter().rect_filled(c_rect, Rounding::same(8.0), c_fill);
                                ui.painter().rect_stroke(
                                    c_rect,
                                    Rounding::same(8.0),
                                    Stroke::new(
                                        1.0_f32,
                                        if medal {
                                            border_col()
                                        } else {
                                            Color32::from_rgb(52, 52, 58)
                                        },
                                    ),
                                );
                                ui.painter().text(
                                    c_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    tr_ui("Change Picture"),
                                    FontId::proportional(12.0),
                                    text_primary(),
                                );
                                if c_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    if let Some(chosen) = pick_image_file_dialog() {
                                        state.snapshot.config.profile_avatar_path = chosen;
                                        cfg_changed = true;
                                    }
                                }

                                if !state.snapshot.config.profile_avatar_path.trim().is_empty() {
                                    let (r_rect, r_resp) =
                                        ui.allocate_exact_size(Vec2::new(60.0, 30.0), Sense::click());
                                    let r_fill = if medal {
                                        if r_resp.hovered() { card_hover() } else { pill_bg() }
                                    } else if r_resp.hovered() {
                                        Color32::from_rgb(39, 39, 42)
                                    } else {
                                        Color32::from_rgb(17, 17, 19)
                                    };
                                    ui.painter().rect_filled(r_rect, Rounding::same(8.0), r_fill);
                                    ui.painter().rect_stroke(
                                        r_rect,
                                        Rounding::same(8.0),
                                        Stroke::new(
                                            1.0_f32,
                                            if medal {
                                                border_col()
                                            } else {
                                                Color32::from_rgb(45, 45, 50)
                                            },
                                        ),
                                    );
                                    ui.painter().text(
                                        r_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        tr_ui("Reset"),
                                        FontId::proportional(12.0),
                                        text_muted(),
                                    );
                                    if r_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                        state.snapshot.config.profile_avatar_path.clear();
                                        cfg_changed = true;
                                    }
                                }
                            });
                        });
                        settings_divider(ui);

                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(tr_ui("Display Name"))
                                        .size(13.0)
                                        .strong()
                                        .color(text_primary()),
                                );
                                ui.label(
                                    RichText::new(tr_ui("How would you like to be called?"))
                                        .size(12.0)
                                        .color(text_muted()),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                egui::Frame::none()
                                    .fill(if is_medal_theme() {
                                        card_bg()
                                    } else {
                                        Color32::from_rgb(9, 9, 11)
                                    })
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        if is_medal_theme() {
                                            border_col()
                                        } else {
                                            Color32::from_rgb(45, 45, 52)
                                        },
                                    ))
                                    .rounding(Rounding::same(8.0))
                                    .inner_margin(Margin::symmetric(10.0, 7.0))
                                    .show(ui, |ui| {
                                        let resp = ui.add(
                                            egui::TextEdit::singleline(
                                                &mut state.snapshot.config.profile_name,
                                            )
                                            .desired_width(200.0)
                                            .frame(false)
                                            .hint_text(tr_ui("Enter your name..."))
                                            .font(FontId::proportional(12.0))
                                            .text_color(text_primary()),
                                        );
                                        if resp.changed() {
                                            cfg_changed = true;
                                        }
                                    });
                            });
                        });
                    });
                    ui.add_space(if is_medal_theme() { 16.0 } else { 10.0 });
                    settings_card(ui, |ui| {
                        let bg_path = state.snapshot.config.background_image_path.clone();
                        let bg_sub = if bg_path.is_empty() {
                            "Optional PNG/JPG/GIF or looping MP4/MOV behind Fluent UI".to_owned()
                        } else {
                            truncate_text(&bg_path, 52)
                        };
                        settings_row(
                            ui,
                            UiIcon::Monitor,
                            accent.color(),
                            "Background Image / Video",
                            &bg_sub,
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    if !bg_path.is_empty() {
                                        let (r_rect, r_resp) =
                                            ui.allocate_exact_size(Vec2::new(60.0, 28.0), Sense::click());
                                        paint_swept_pill_box(ui.painter(), r_rect, 8.0, r_resp.hovered(), false);
                                        ui.painter().text(
                                            r_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            tr_ui("Reset"),
                                            FontId::proportional(12.0),
                                            text_primary(),
                                        );
                                        if r_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                            state.start_theme_reveal(
                                                r_rect.center(),
                                                now_secs,
                                                accent.color(),
                                                state.snapshot.config.background_brightness,
                                            );
                                            state.snapshot.config.background_image_path.clear();
                                            state.snapshot.config.auto_adjust_palette = false;
                                            state.snapshot.config.set_theme_accent_rgb(None);
                                            state.bg_cache_key = None;
                                            state.bg_texture = None;
                                            state.bg_ambient_tint = None;
                                            cfg_changed = true;
                                        }
                                    }
                                    let (b_rect, b_resp) =
                                        ui.allocate_exact_size(Vec2::new(124.0, 28.0), Sense::click());
                                    paint_swept_pill_box(ui.painter(), b_rect, 6.0, b_resp.hovered(), false);
                                    ui.painter().text(
                                        b_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        tr_ui("Choose File..."),
                                        FontId::proportional(12.0),
                                        text_primary(),
                                    );
                                    if b_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                        if let Some(chosen) = pick_image_file_dialog() {
                                            state.start_theme_reveal(
                                                b_rect.center(),
                                                now_secs,
                                                accent.color(),
                                                state.snapshot.config.background_brightness,
                                            );
                                            state.snapshot.config.background_image_path = chosen;
                                            state.bg_cache_key = None;
                                            if let Some(rgb) = state.ensure_background_loaded(ui.ctx()) {
                                                if state.snapshot.config.auto_adjust_palette {
                                                    state.snapshot.config.set_theme_accent_rgb(Some(rgb));
                                                }
                                            }
                                            cfg_changed = true;
                                        }
                                    }
                                });
                            },
                        );

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Bitrate,
                            text_muted(),
                            "Background Blur",
                            "Soften custom background image or video behind cards and navigation",
                            |ui| {
                                let blur_col = sweep_color(ui.cursor().right_top(), accent.color());
                                ui.label(
                                    RichText::new(format!("{} px", state.snapshot.config.background_blur))
                                        .size(13.0)
                                        .strong()
                                        .color(blur_col),
                                );
                            },
                        );
                        ui.add_space(4.0);
                        let mut blur_f = state.snapshot.config.background_blur as f32;
                        if custom_slider(ui, "bg_blur_slider", &mut blur_f, 0.0, 40.0, accent.color()) {
                            let next_blur = blur_f.round() as u32;
                            if next_blur != state.snapshot.config.background_blur {
                                state.snapshot.config.background_blur = next_blur;
                                cfg_changed = true;
                            }
                        }
                        ui.add_space(6.0);

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Monitor,
                            text_muted(),
                            "Background Brightness",
                            "Adjust wallpaper dimming for contrast behind translucent UI",
                            |ui| {
                                let br_col = sweep_color(ui.cursor().right_top(), accent.color());
                                ui.label(
                                    RichText::new(format!(
                                        "{}%",
                                        state.snapshot.config.background_brightness
                                    ))
                                    .size(13.0)
                                    .strong()
                                    .color(br_col),
                                );
                            },
                        );
                        ui.add_space(4.0);
                        let mut bright_f = state.snapshot.config.background_brightness as f32;
                        if custom_slider(
                            ui,
                            "bg_brightness_slider",
                            &mut bright_f,
                            5.0,
                            100.0,
                            accent.color(),
                        ) {
                            let next_b = bright_f.round() as u32;
                            if next_b != state.snapshot.config.background_brightness {
                                state.snapshot.config.background_brightness = next_b;
                                cfg_changed = true;
                            }
                        }
                        ui.add_space(6.0);

                        settings_divider(ui);

                        let has_bg = !state.snapshot.config.background_image_path.trim().is_empty();
                        if !has_bg && state.snapshot.config.auto_adjust_palette {
                            state.snapshot.config.auto_adjust_palette = false;
                            cfg_changed = true;
                        }
                        let auto_row = ui.add_enabled_ui(has_bg, |ui| {
                            settings_row(
                                ui,
                                UiIcon::Palette,
                                if has_bg { accent.color() } else { text_dim() },
                                "Auto-Adjust Palette from Background",
                                if has_bg {
                                    "Automatically theme accent and gradients from your chosen image"
                                } else {
                                    "Choose a Background Picture above to enable auto palette"
                                },
                                |ui| {
                                    if toggle_switch(
                                        ui,
                                        "auto_palette_switch",
                                        &mut state.snapshot.config.auto_adjust_palette,
                                        accent.color(),
                                    ) {
                                        state.start_theme_reveal(
                                            ui.min_rect().center(),
                                            now_secs,
                                            accent.color(),
                                            state.snapshot.config.background_brightness,
                                        );
                                        if state.snapshot.config.auto_adjust_palette {
                                            if !state.snapshot.config.background_image_path.is_empty() {
                                                state.bg_cache_key = None;
                                                if let Some(rgb) = state.ensure_background_loaded(ui.ctx()) {
                                                    if state.snapshot.config.auto_adjust_palette {
                                                        state.snapshot.config.set_theme_accent_rgb(Some(rgb));
                                                    }
                                                }
                                            }
                                        } else {
                                            state.snapshot.config.set_theme_accent_rgb(None);
                                        }
                                        cfg_changed = true;
                                    }
                                },
                            );
                        });
                        if !has_bg {
                            auto_row
                                .response
                                .on_disabled_hover_text("Choose a Background Picture first");
                        }

                        let show_accent = !state.snapshot.config.auto_adjust_palette;
                        let accent_anim = ui.ctx().animate_bool_with_time(
                            Id::new("accent_row_anim"),
                            show_accent,
                            0.18,
                        );
                        if !is_medal_theme() && accent_anim > 0.01 {
                            ui.scope(|ui| {
                                ui.multiply_opacity(accent_anim);
                                settings_divider(ui);

                                settings_row(
                                    ui,
                                    UiIcon::Palette,
                                    accent.color(),
                                    "Windows 11 Accent Color",
                                    "Themes active indicators, buttons, storage ring, and Mica glow",
                                    |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 8.0;
                                            for swatch in AccentColor::ALL {
                                                let sc = swatch.color();
                                                let active = state
                                                    .snapshot
                                                    .config
                                                    .custom_accent_rgb
                                                    .is_none()
                                                    && state.snapshot.config.accent_color == swatch;
                                                let (s_rect, s_resp) =
                                                    ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                                                if active {
                                                    ui.painter().circle_stroke(
                                                        s_rect.center(),
                                                        12.5,
                                                        Stroke::new(1.8_f32, Color32::WHITE),
                                                    );
                                                }
                                                ui.painter().circle_filled(s_rect.center(), 9.5, sc);
                                                if s_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                    state.start_theme_reveal(
                                                        s_rect.center(),
                                                        now_secs,
                                                        accent.color(),
                                                        state.snapshot.config.background_brightness,
                                                    );
                                                    state.snapshot.config.accent_color = swatch;
                                                    state.snapshot.config.custom_accent_rgb = None;
                                                    cfg_changed = true;
                                                }
                                            }
                                            let disp_ac = sweep_color(
                                                ui.cursor().right_top() - Vec2::new(18.0, -12.0),
                                                accent.color(),
                                            );
                                            let mut rgb = [
                                                disp_ac.r(),
                                                disp_ac.g(),
                                                disp_ac.b(),
                                            ];
                                            if ui.color_edit_button_srgb(&mut rgb).changed() {
                                                state.snapshot.config.custom_accent_rgb = Some(rgb);
                                                cfg_changed = true;
                                            }
                                        });
                                    },
                                );
                            });
                        }

                        settings_divider(ui);

                        settings_row(
                            ui,
                            UiIcon::Library,
                            accent.color(),
                            "SteamGridDB Game Icons (Optional)",
                            "Fetches real game cover icons for library cards instead of letter badges",
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let key_bg_idx = ui.painter().add(Shape::Noop);
                                    let key_frame = egui::Frame::none()
                                        .fill(Color32::TRANSPARENT)
                                        .stroke(Stroke::new(1.0_f32, border_col()))
                                        .rounding(Rounding::same(6.0))
                                        .inner_margin(Margin::symmetric(8.0, 5.0))
                                        .show(ui, |ui| {
                                            ui.add(
                                                TextEdit::singleline(
                                                    &mut state.snapshot.config.steamgriddb_api_key,
                                                )
                                                .password(true)
                                                .frame(false)
                                                .desired_width(145.0)
                                                .hint_text(tr_ui("Paste API key...")),
                                            )
                                        });
                                    let kf_rect = key_frame.response.rect;
                                    let kf_shapes =
                                        build_swept_panel_shapes(kf_rect, pill_bg(), ui_pal_new().pill_bg, 6.0);
                                    ui.painter()
                                        .with_clip_rect(kf_rect)
                                        .set(key_bg_idx, Shape::Vec(kf_shapes));
                                    let key_resp = key_frame.inner.on_hover_text(tr_ui(
                                        "Optional: paste a free API key from steamgriddb.com/profile/preferences/api to download real game cover icons for Home, Folders, and filter pills. Leave blank for default letter badges.",
                                    ));
                                    if key_resp.changed() {
                                        state.clear_game_icon_cache();
                                        cfg_changed = true;
                                    }
                                    if key_resp.lost_focus() {
                                        state.clear_game_icon_cache();
                                        cfg_changed = true;
                                    }
                                    if modal_action_pill(
                                        ui,
                                        UiIcon::Link,
                                        "Get Key",
                                        text_primary(),
                                        pill_bg(),
                                        border_col(),
                                        text_muted(),
                                    ) {
                                        open_url(STEAMGRIDDB_API_KEY_URL);
                                    }
                                    let rf_fg = contrasting_fg(accent.color());
                                    if modal_action_pill(
                                        ui,
                                        UiIcon::Check,
                                        "Refresh",
                                        rf_fg,
                                        accent.color(),
                                        accent.color(),
                                        rf_fg,
                                    ) {
                                        state.refresh_all_game_assets();
                                        cfg_changed = true;
                                    }
                                });
                            },
                        );
                    });

                    ui.add_space(18.0);
                }

                if show_cat(
                    SettingsCategory::Updates,
                    "updates version github release check install",
                ) {
                    let lang = state.snapshot.config.language;
                    settings_section_header(
                        ui,
                        rewind::i18n::tr(lang, "Updates"),
                        Some("github.com/BioBuch/Rewind/releases"),
                    );
                    settings_card(ui, |ui| {
                        let status_sub = match &state.update_status {
                            UpdateStatus::Idle => format!("{} v{CURRENT_VERSION}", tr_ui("Installed version:")),
                            UpdateStatus::Checking => tr_ui("Checking GitHub Releases...").to_owned(),
                            UpdateStatus::UpToDate => {
                                format!("Up to date (v{CURRENT_VERSION} is the latest release)")
                            }
                            UpdateStatus::Available(info) => {
                                format!("Update required: {} available", info.tag_name)
                            }
                            UpdateStatus::Downloading(info) => {
                                format!("Downloading {} installer...", info.tag_name)
                            }
                            UpdateStatus::Error(_, err) => format!("Update failed: {err}"),
                            UpdateStatus::CheckFailed(err) => err.clone(),
                        };
                        ui.horizontal(|ui| {
                            let (icon_box, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
                            if let Some(tex) = &state.app_icon_texture {
                                ui.painter().image(
                                    tex.id(),
                                    icon_box,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            }
                            ui.add_space(8.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.label(
                                    RichText::new(format!("Rewind v{CURRENT_VERSION}"))
                                        .size(13.0)
                                        .strong()
                                        .color(text_primary()),
                                );
                                ui.label(
                                    RichText::new(&status_sub)
                                        .size(12.0)
                                        .color(text_muted()),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    if modal_action_pill(
                                        ui,
                                        UiIcon::Link,
                                        "Releases",
                                        text_primary(),
                                        pill_bg(),
                                        border_col(),
                                        text_muted(),
                                    ) {
                                        open_url(RELEASES_PAGE_URL);
                                    }
                                    let checking = matches!(
                                        state.update_status,
                                        UpdateStatus::Checking | UpdateStatus::Downloading(_)
                                    );
                                    let chk_lbl = if checking { "Checking..." } else { "Check Now" };
                                    let chk_fg = contrasting_fg(accent.color());
                                    if modal_action_pill(
                                        ui,
                                        UiIcon::Check,
                                        chk_lbl,
                                        chk_fg,
                                        accent.color(),
                                        accent.color(),
                                        chk_fg,
                                    ) && !checking
                                    {
                                        state.trigger_update_check(true);
                                    }
                                });
                            });
                        });
                    });

                    ui.add_space(28.0);
                }
            });
            });
        });
            },
        );
    });

    if cfg_changed {
        state.pending_config_update = Some(state.snapshot.config.clone());
        state.pending_config_at = now_secs;
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(80));
    }
}

fn render_active_popover(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    anchor: Option<Rect>,
    now_secs: f64,
) -> Option<Rect> {
    if state.active_popup == ActivePopup::None {
        return None;
    }
    let anchor = anchor?;
    let accent = ThemeAccent::from_config(&state.snapshot.config);

    let (width, right_align) = match state.active_popup {
        ActivePopup::CaptureSource => (256.0, false),
        ActivePopup::ClipLength => (216.0, false),
        ActivePopup::VideoQuality => (356.0, false),
        ActivePopup::Notifications => (296.0, true),
        ActivePopup::Profile => (236.0, true),
        ActivePopup::SortMenu => (132.0, true),
        ActivePopup::SettingsClipLength => (144.0, true),
        ActivePopup::SettingsPostClipTail => (144.0, true),
        ActivePopup::SettingsResolution => (292.0, true),
        ActivePopup::SettingsFps => (228.0, true),
        ActivePopup::SettingsCodec => (160.0, true),
        ActivePopup::SettingsEncoder => (172.0, true),
        ActivePopup::SettingsRateControl => (150.0, true),
        ActivePopup::SettingsContainer => (132.0, true),
        ActivePopup::SettingsGameAudio
        | ActivePopup::SettingsMicDevice
        | ActivePopup::SettingsVoiceApp
        | ActivePopup::SettingsMusicApp => (240.0, true),
        ActivePopup::SettingsCustomGameApp | ActivePopup::SettingsIgnoredGameApp => (284.0, true),
        ActivePopup::SettingsLanguage => (184.0, true),
        ActivePopup::None => return None,
    };

    let screen = ctx.screen_rect();
    let target_x = if right_align {
        (anchor.right() - width).max(8.0)
    } else {
        anchor.left().min(screen.right() - width - 8.0)
    };
    let anim_t = anim_open_progress(
        ctx,
        Id::new("popover_open_anim"),
        state.active_popup as u64,
        now_secs,
        0.16,
    );
    let eased = 1.0 - (1.0 - anim_t).powi(3);
    let origin_dx = if right_align { 14.0 } else { -14.0 };
    let x = target_x + (1.0 - eased) * origin_dx;
    let target_y = (anchor.bottom() + 6.0).min(screen.bottom() - 220.0);
    let origin_dy = if anchor.center().y > target_y { 10.0 } else { -10.0 };
    let y = target_y + (1.0 - eased) * origin_dy;

    let area_resp = egui::Area::new(Id::new("floating_popover"))
        .order(Order::Foreground)
        .fixed_pos(Pos2::new(x, y))
        .show(ctx, |ui| {
            ui.set_opacity(anim_t);
            egui::Frame::none()
                .fill(popover_bg())
                .stroke(Stroke::new(1.0_f32, border_bright()))
                .rounding(Rounding::same(if is_medal_theme() { 14.0 } else { 10.0 }))
                .inner_margin(Margin::same(8.0))
                .shadow(Shadow {
                    offset: Vec2::new(0.0, 10.0),
                    blur: 28.0,
                    spread: 0.0,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, (165.0 * anim_t) as u8),
                })
                .show(ui, |ui| {
                    ui.set_width(width - 16.0);
                    match state.active_popup {
                        ActivePopup::CaptureSource => {
                            popover_section_title(ui, "CAPTURE SOURCE");
                            let auto_sel = state.snapshot.manual_source.is_none();
                            let auto_lbl = if let Some(g) = &state.snapshot.active_game {
                                format!("Auto ({g})")
                            } else {
                                tr_ui("Auto (Active Game)").to_owned()
                            };
                            if popover_check_item(ui, &auto_lbl, None, auto_sel, accent) {
                                state.dispatch_ipc(IpcRequest::SetCaptureSource(None), now_secs);
                                state.active_popup = ActivePopup::None;
                            }
                            let desk_sel = state.snapshot.manual_source.as_deref() == Some("Desktop");
                            if popover_check_item(
                                ui,
                                tr_ui("Desktop (DXGI / WGC)"),
                                Some(tr_ui("Capture primary monitor")),
                                desk_sel,
                                accent,
                            ) {
                                state.dispatch_ipc(
                                    IpcRequest::SetCaptureSource(Some("Desktop".to_owned())),
                                    now_secs,
                                );
                                state.active_popup = ActivePopup::None;
                            }
                            ui.add_space(4.0);
                            settings_divider(ui);
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.add_space(6.0);
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(tr_ui("Auto-Switch to Game"))
                                            .size(12.0)
                                            .color(text_primary()),
                                    );
                                    ui.label(
                                        RichText::new(tr_ui("Switch from Desktop on launch"))
                                            .size(11.0)
                                            .color(text_muted()),
                                    );
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.add_space(4.0);
                                    if toggle_switch(
                                        ui,
                                        "auto_switch_game_pop",
                                        &mut state.snapshot.config.auto_switch_to_game,
                                        accent.color(),
                                    ) {
                                        state.push_config_update(now_secs);
                                    }
                                });
                            });
                        }
                        ActivePopup::ClipLength => {
                            popover_section_title(ui, "CLIP LENGTH");
                            ui.label(
                                RichText::new(format!(
                                    "Current: {}",
                                    state.snapshot.config.clip_length.settings_label()
                                ))
                                .size(12.0)
                                .color(text_muted()),
                            );
                            ui.add_space(8.0);
                            if popover_settings_link_btn(ui, "Go to Clipping Settings", accent) {
                                state.settings_category = SettingsCategory::Clipping;
                                state.settings_search.clear();
                                state.navigate(NavTab::Settings);
                            }
                        }
                        ActivePopup::VideoQuality => {
                            popover_section_title(ui, "RESOLUTION");
                            for res in Resolution::ALL {
                                if popover_check_item(
                                    ui,
                                    res.label(),
                                    res.sublabel(),
                                    state.snapshot.config.resolution == res,
                                    accent,
                                ) {
                                    state.snapshot.config.resolution = res;
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                            ui.add_space(4.0);
                            settings_divider(ui);
                            ui.add_space(4.0);
                            popover_section_title(ui, "FRAME RATE");
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                for fps in FrameRate::ALL {
                                    let codec_ok = true;
                                    let active = state.snapshot.config.fps == fps;
                                    let bg = if active {
                                        accent.soft_bg()
                                    } else {
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 10)
                                    };
                                    let stroke_col = if active {
                                        accent.color()
                                    } else {
                                        border_col()
                                    };
                                    let txt_col = if !codec_ok {
                                        text_dim()
                                    } else if active {
                                        accent.color()
                                    } else {
                                        text_muted()
                                    };
                                    let btn = ui.add_enabled(
                                        codec_ok,
                                        egui::Button::new(
                                            RichText::new(fps.compact_label())
                                                .size(12.0)
                                                .color(txt_col),
                                        )
                                        .fill(bg)
                                        .stroke(Stroke::new(1.0_f32, stroke_col))
                                        .rounding(Rounding::same(6.0))
                                        .min_size(Vec2::new(58.0, 26.0)),
                                    );
                                    if btn.clicked() && codec_ok {
                                        state.snapshot.config.fps = fps;
                                        state.push_config_update(now_secs);
                                        state.active_popup = ActivePopup::None;
                                    }
                                }
                            });
                            ui.add_space(4.0);
                            let budget = state.snapshot.hardware.encode_budget_pixels_per_sec;
                            let h264_warn = state.snapshot.config.codec == VideoCodec::H264
                                && state.snapshot.config.fps == FrameRate::Fps120
                                && budget > 0
                                && !state.snapshot.config.h264_120fps_ok;
                            let over_budget = budget > 0
                                && !state.snapshot.config.fits_encode_budget(budget);
                            if h264_warn || over_budget {
                                let warn_txt = if h264_warn {
                                    "H.264 120fps may drop frames on this GPU; HEVC/AV1 recommended"
                                } else {
                                    "Selected preset exceeds measured GPU budget; may drop frames"
                                };
                                ui.label(
                                    RichText::new(warn_txt)
                                        .size(11.0)
                                        .color(Color32::from_rgb(245, 190, 90)),
                                );
                                ui.add_space(4.0);
                            }
                            if popover_settings_link_btn(ui, "More Capture Settings", accent) {
                                state.settings_category = SettingsCategory::Capture;
                                state.settings_search.clear();
                                state.navigate(NavTab::Settings);
                            }
                        }
                        ActivePopup::Notifications => {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(tr_ui("Recent Events"))
                                        .size(13.0)
                                        .strong()
                                        .color(text_primary()),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let link = ui.add(
                                        egui::Button::new(
                                            RichText::new(tr_ui("View Library"))
                                                .size(12.0)
                                                .color(accent.color()),
                                        )
                                        .frame(false),
                                    );
                                    if link.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                        state.navigate(NavTab::AllClips);
                                    }
                                });
                            });
                            ui.add_space(6.0);
                            if state.snapshot.recent_events.is_empty() && state.snapshot.clips.is_empty()
                            {
                                ui.label(
                                    RichText::new(tr_ui("No captures or daemon events yet."))
                                        .size(12.0)
                                        .color(text_muted()),
                                );
                            } else {
                                for ev in state.snapshot.recent_events.iter().take(5) {
                                    ui.label(
                                        RichText::new(format!(
                                            "• {} ({})",
                                            ev.message,
                                            RewindUiState::format_relative_unix(ev.unix_secs)
                                        ))
                                        .size(11.0)
                                        .color(text_primary()),
                                    );
                                    ui.add_space(3.0);
                                }
                            }
                        }
                        ActivePopup::Profile => {
                            ui.add_space(4.0);
                            let fallback_user = std::env::var("USERNAME")
                                .unwrap_or_else(|_| "Local User".to_owned());
                            let display_name = if state.snapshot.config.profile_name.trim().is_empty() {
                                fallback_user
                            } else {
                                state.snapshot.config.profile_name.trim().to_owned()
                            };
                            ui.horizontal(|ui| {
                                let (av_r, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                                paint_user_avatar(
                                    ui.painter(),
                                    av_r,
                                    state.profile_avatar_texture.as_ref(),
                                    accent.color(),
                                    false,
                                );
                                ui.add_space(6.0);
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(&display_name).size(13.0).strong().color(text_primary()));
                                    ui.label(
                                        RichText::new(format!(
                                            "{} • {:.1} MB",
                                            state.snapshot.hardware.encoder_backend,
                                            state.snapshot.daemon_ram_mb
                                        ))
                                        .size(11.0)
                                        .color(text_muted()),
                                    );
                                });
                            });
                            ui.add_space(8.0);
                            settings_divider(ui);
                            ui.add_space(4.0);
                            if popover_simple_item(ui, "Edit Profile") {
                                state.settings_category = SettingsCategory::Personalization;
                                state.navigate(NavTab::Settings);
                            }
                            if popover_simple_item(ui, "Manage Storage") {
                                state.settings_category = SettingsCategory::Storage;
                                state.navigate(NavTab::Settings);
                            }
                            if popover_simple_item(ui, "Recorder Settings") {
                                state.settings_category = SettingsCategory::Capture;
                                state.navigate(NavTab::Settings);
                            }
                            if popover_simple_item(ui, "Rescan Clips Folder") {
                                state.dispatch_ipc(IpcRequest::SyncLibrary, now_secs);
                                state.active_popup = ActivePopup::None;
                            }
                        }
                        ActivePopup::SortMenu => {
                            for ord in SortOrder::ALL {
                                if popover_check_item(
                                    ui,
                                    ord.label(),
                                    None,
                                    state.sort_order == ord,
                                    accent,
                                ) {
                                    state.sort_order = ord;
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsClipLength => {
                            for len in ClipLength::ALL {
                                if popover_check_item(
                                    ui,
                                    len.settings_label(),
                                    None,
                                    state.snapshot.config.clip_length == len,
                                    accent,
                                ) {
                                    state.snapshot.config.clip_length = len;
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsPostClipTail => {
                            for (secs, lbl) in [
                                (0_u32, "Instant"),
                                (5, "5 seconds"),
                                (10, "10 seconds"),
                                (15, "15 seconds"),
                            ] {
                                if popover_check_item(
                                    ui,
                                    lbl,
                                    None,
                                    state.snapshot.config.clip_post_buffer_secs == secs,
                                    accent,
                                ) {
                                    state.snapshot.config.clip_post_buffer_secs = secs;
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsResolution => {
                            let budget = state.snapshot.hardware.encode_budget_pixels_per_sec;
                            for res in Resolution::ALL {
                                if popover_check_item(
                                    ui,
                                    res.label(),
                                    res.sublabel(),
                                    state.snapshot.config.resolution == res,
                                    accent,
                                ) {
                                    state.snapshot.config.resolution = res;
                                    if budget > 0 && !state.snapshot.config.fits_encode_budget(budget)
                                    {
                                        let mut matched = false;
                                        for candidate in [
                                            FrameRate::Fps120,
                                            FrameRate::Fps60,
                                            FrameRate::Fps30,
                                        ] {
                                            if state.snapshot.config.codec == VideoCodec::H264
                                                && candidate == FrameRate::Fps120
                                            {
                                                continue;
                                            }
                                            let mut probe = state.snapshot.config.clone();
                                            probe.fps = candidate;
                                            if probe.fits_encode_budget(budget) {
                                                state.snapshot.config.fps = candidate;
                                                matched = true;
                                                break;
                                            }
                                        }
                                        if !matched {
                                            state.snapshot.config.fps = FrameRate::Fps30;
                                        }
                                    }
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsFps => {
                            let budget = state.snapshot.hardware.encode_budget_pixels_per_sec;
                            for fps in FrameRate::ALL {
                                let h264_120 = state.snapshot.config.codec == VideoCodec::H264
                                    && fps == FrameRate::Fps120;
                                let sub = h264_120.then_some("Requires HEVC or AV1");
                                if popover_check_item_enabled(
                                    ui,
                                    fps.label(),
                                    sub,
                                    state.snapshot.config.fps == fps,
                                    accent,
                                    !h264_120,
                                ) {
                                    state.snapshot.config.fps = fps;
                                    if budget > 0 && !state.snapshot.config.fits_encode_budget(budget)
                                    {
                                        let mut matched = false;
                                        for candidate in [
                                            Resolution::P1440,
                                            Resolution::P1080,
                                            Resolution::P720,
                                        ] {
                                            let mut probe = state.snapshot.config.clone();
                                            probe.resolution = candidate;
                                            if probe.fits_encode_budget(budget) {
                                                state.snapshot.config.resolution = candidate;
                                                matched = true;
                                                break;
                                            }
                                        }
                                        if !matched {
                                            state.snapshot.config.resolution = Resolution::P720;
                                        }
                                    }
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsCodec => {
                            for codec in VideoCodec::ALL {
                                let supported = state.snapshot.hardware.is_codec_supported(codec);
                                let sub = (!supported).then_some("Unsupported on this GPU");
                                if popover_check_item_enabled(
                                    ui,
                                    codec.label(),
                                    sub,
                                    state.snapshot.config.codec == codec,
                                    accent,
                                    supported,
                                ) && supported
                                {
                                    state.snapshot.config.codec = codec;
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsEncoder => {
                            for enc in [
                                EncoderPreference::Nvenc,
                                EncoderPreference::Amf,
                                EncoderPreference::Qsv,
                            ] {
                                let supported = state.snapshot.hardware.is_encoder_supported(enc);
                                let sub = if supported {
                                    Some("Detected on your GPU")
                                } else {
                                    Some("Not available on this GPU")
                                };
                                if popover_check_item_enabled(
                                    ui,
                                    enc.label(),
                                    sub,
                                    state.snapshot.config.encoder_preference == enc,
                                    accent,
                                    supported,
                                ) && supported
                                {
                                    state.snapshot.config.encoder_preference = enc;
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsRateControl => {
                            for rc in [RateControl::Cqp, RateControl::Cbr] {
                                if popover_check_item(
                                    ui,
                                    rc.label(),
                                    None,
                                    state.snapshot.config.rate_control == rc,
                                    accent,
                                ) {
                                    state.snapshot.config.rate_control = rc;
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsContainer => {
                            for ct in [ContainerFormat::Mp4, ContainerFormat::Mkv] {
                                if popover_check_item(
                                    ui,
                                    ct.label(),
                                    None,
                                    state.snapshot.config.container == ct,
                                    accent,
                                ) {
                                    state.snapshot.config.container = ct;
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsGameAudio => {
                            let devs = state.snapshot.audio_outputs.clone();
                            for dev in devs {
                                let sel = state.snapshot.config.game_audio_device == dev;
                                if popover_check_item(ui, &dev, None, sel, accent) {
                                    state.snapshot.config.game_audio_device = dev;
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsMicDevice => {
                            let devs = state.snapshot.audio_inputs.clone();
                            for dev in devs {
                                let sel = state.snapshot.config.mic_device == dev;
                                if popover_check_item(ui, &dev, None, sel, accent) {
                                    state.snapshot.config.mic_device = dev;
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsVoiceApp => {
                            let mut options = vec!["None".to_owned()];
                            for app in &state.snapshot.active_audio_apps {
                                if !app.eq_ignore_ascii_case("rewind.exe")
                                    && !app.eq_ignore_ascii_case("rewind-daemon.exe")
                                    && !options.iter().any(|o| o.eq_ignore_ascii_case(app))
                                {
                                    options.push(app.clone());
                                }
                            }
                            for app in options {
                                let sel = if app == "None" {
                                    state.snapshot.config.voice_comms_app.trim().is_empty()
                                        || state
                                            .snapshot
                                            .config
                                            .voice_comms_app
                                            .eq_ignore_ascii_case("None")
                                } else {
                                    state
                                        .snapshot
                                        .config
                                        .voice_comms_app
                                        .eq_ignore_ascii_case(&app)
                                };
                                if popover_check_item(ui, &app, None, sel, accent) {
                                    state.snapshot.config.voice_comms_app = if app == "None" {
                                        String::new()
                                    } else {
                                        app
                                    };
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsMusicApp => {
                            let mut options = vec!["None".to_owned()];
                            for app in &state.snapshot.active_audio_apps {
                                if !app.eq_ignore_ascii_case("rewind.exe")
                                    && !app.eq_ignore_ascii_case("rewind-daemon.exe")
                                    && !options.iter().any(|o| o.eq_ignore_ascii_case(app))
                                {
                                    options.push(app.clone());
                                }
                            }
                            for app in options {
                                let sel = if app == "None" {
                                    state.snapshot.config.music_app.trim().is_empty()
                                        || state.snapshot.config.music_app.eq_ignore_ascii_case("None")
                                } else {
                                    state.snapshot.config.music_app.eq_ignore_ascii_case(&app)
                                };
                                if popover_check_item(ui, &app, None, sel, accent) {
                                    state.snapshot.config.music_app = if app == "None" {
                                        String::new()
                                    } else {
                                        app
                                    };
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::SettingsCustomGameApp | ActivePopup::SettingsIgnoredGameApp => {
                            let is_custom =
                                state.active_popup == ActivePopup::SettingsCustomGameApp;
                            let apps = state.running_window_apps.clone();
                            if apps.is_empty() {
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(tr_ui("No running apps found"))
                                        .size(12.0)
                                        .color(text_muted()),
                                );
                                ui.add_space(4.0);
                            } else {
                                egui::ScrollArea::vertical()
                                    .id_salt("running_game_apps_scroll")
                                    .max_height(280.0)
                                    .show(ui, |ui| {
                                        for app in apps {
                                            let entry = normalize_game_entry(&app.exe_name);
                                            let in_custom = state
                                                .snapshot
                                                .config
                                                .custom_games
                                                .iter()
                                                .any(|x| x.eq_ignore_ascii_case(&entry));
                                            let in_ignored = state
                                                .snapshot
                                                .config
                                                .ignored_games
                                                .iter()
                                                .any(|x| x.eq_ignore_ascii_case(&entry));
                                            let is_active = state
                                                .snapshot
                                                .active_game
                                                .as_deref()
                                                .is_some_and(|g| {
                                                    g.eq_ignore_ascii_case(&app.exe_name)
                                                        || g.eq_ignore_ascii_case(&app.window_title)
                                                });
                                            let sel = if is_custom { in_custom } else { in_ignored };
                                            let status_tag = if is_active {
                                                Some(tr_ui("Active"))
                                            } else if is_custom && in_ignored {
                                                Some(tr_ui("In Ignored"))
                                            } else if !is_custom && in_custom {
                                                Some(tr_ui("In Recognized"))
                                            } else {
                                                None
                                            };
                                            let sub = match status_tag {
                                                Some(tag) => format!("{}  •  {tag}", app.exe_name),
                                                None => app.exe_name.clone(),
                                            };
                                            if popover_check_item(
                                                ui,
                                                &app.window_title,
                                                Some(&sub),
                                                sel,
                                                accent,
                                            ) {
                                                let (primary, opposite) = if is_custom {
                                                    (
                                                        &mut state.snapshot.config.custom_games,
                                                        &mut state.snapshot.config.ignored_games,
                                                    )
                                                } else {
                                                    (
                                                        &mut state.snapshot.config.ignored_games,
                                                        &mut state.snapshot.config.custom_games,
                                                    )
                                                };
                                                if sel {
                                                    primary
                                                        .retain(|x| !x.eq_ignore_ascii_case(&entry));
                                                } else {
                                                    opposite
                                                        .retain(|x| !x.eq_ignore_ascii_case(&entry));
                                                    primary.push(entry);
                                                }
                                                state.push_config_update(now_secs);
                                                state.active_popup = ActivePopup::None;
                                            }
                                        }
                                    });
                            }
                        }
                        ActivePopup::SettingsLanguage => {
                            for lang in rewind::config::AppLanguage::ALL {
                                let sel = state.snapshot.config.language == lang;
                                if popover_check_item(ui, lang.label(), None, sel, accent) {
                                    state.snapshot.config.language = lang;
                                    state.push_config_update(now_secs);
                                    state.active_popup = ActivePopup::None;
                                }
                            }
                        }
                        ActivePopup::None => {}
                    }
                });
        });

    Some(area_resp.response.rect)
}

fn format_m_ss(secs: f32) -> String {
    let s = secs.max(0.0).floor() as u32;
    format!("{}:{:02}", s / 60, s % 60)
}

fn format_file_size(bytes: u64) -> String {
    let mb = (bytes as f32) / (1024.0 * 1024.0);
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{:.1} MB", mb)
    }
}

fn snap_rect_to_pixels(rect: Rect, ppp: f32) -> Rect {
    let snap = |v: f32| (v * ppp).round() / ppp;
    Rect::from_min_max(
        Pos2::new(snap(rect.left()), snap(rect.top())),
        Pos2::new(snap(rect.right()), snap(rect.bottom())),
    )
}

fn preview_fit_and_filter(
    avail: Rect,
    tw: usize,
    th: usize,
    ppp: f32,
    stretch_16_9: bool,
) -> (Rect, bool) {
    if tw == 0 || th == 0 {
        return (snap_rect_to_pixels(avail, ppp), false);
    }
    let tw_f = tw as f32;
    let th_f = th as f32;
    let native_ar = tw_f / th_f;
    let vid_ar = if stretch_16_9 {
        16.0 / 9.0
    } else {
        native_ar
    };
    let rw = (avail.width() * ppp) / tw_f;
    let rh = (avail.height() * ppp) / th_f;
    let ratio = rw.min(rh);
    let want_nearest = (!stretch_16_9 || (native_ar - 16.0 / 9.0).abs() < 0.01)
        && (ratio - 1.0).abs() <= 0.02;
    let draw_sz = if want_nearest {
        Vec2::new(tw_f / ppp, th_f / ppp)
    } else {
        let box_ar = avail.width() / avail.height().max(1.0);
        if box_ar > vid_ar {
            Vec2::new(avail.height() * vid_ar, avail.height())
        } else {
            Vec2::new(avail.width(), avail.width() / vid_ar)
        }
    };
    (
        snap_rect_to_pixels(Rect::from_center_size(avail.center(), draw_sz), ppp),
        want_nearest,
    )
}

const TRIM_SNAP_PX: f32 = 7.0;

fn snap_secs_to_playhead(t: f32, playhead: f32, px_per_sec: f32) -> f32 {
    if px_per_sec > 0.0 && (t - playhead).abs() * px_per_sec <= TRIM_SNAP_PX {
        playhead
    } else {
        t
    }
}

fn render_clip_modal(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    let Some(clip_id) = state.selected_clip_id else {
        return;
    };
    let Some(clip) = state.snapshot.clips.iter().find(|c| c.id == clip_id).cloned() else {
        state.close_clip_modal();
        return;
    };

    let dur = clip.duration_secs.max(0.5);
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let ac = accent.color();

    let (prev_clip_id, next_clip_id) = {
        let filtered = state.filtered_clips();
        let cur_pos = filtered.iter().position(|c| c.id == clip_id);
        (
            cur_pos.and_then(|i| if i > 0 { Some(filtered[i - 1].id) } else { None }),
            cur_pos.and_then(|i| filtered.get(i + 1).map(|c| c.id)),
        )
    };
    let has_unsaved_edits = state.trim_start_secs > 0.05
        || (dur - state.trim_end_secs) > 0.05
        || !state.edit_muted_tracks.is_empty()
        || !state.edit_cut_ranges.is_empty()
        || !state.edit_audio_mute_ranges.is_empty()
        || !state.edit_track_volumes.is_empty()
        || state.edit_solo_track.is_some()
        || !state.edit_split_points.is_empty()
        || !state.edit_audio_split_points.is_empty();

    let modal_blocked = state.edit_discard_prompt_open || state.trim_replace_confirm.is_some();
    let wants_kb = ctx.wants_keyboard_input();
    if !wants_kb {
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if modal_blocked {
                state.edit_discard_prompt_open = false;
                state.trim_replace_confirm = None;
            } else if state.modal_fullscreen {
                state.modal_fullscreen = false;
            } else {
                state.close_clip_modal();
            }
            return;
        }
        if !modal_blocked && ctx.input(|i| i.key_pressed(Key::F)) {
            state.modal_fullscreen = !state.modal_fullscreen;
        }
        if !modal_blocked && ctx.input(|i| i.key_pressed(Key::ArrowLeft)) {
            if let Some(pid) = prev_clip_id {
                if try_nav_clip_id(ctx, state, pid, now_secs, has_unsaved_edits) {
                    return;
                }
            }
        }
        if !modal_blocked && ctx.input(|i| i.key_pressed(Key::ArrowRight)) {
            if let Some(nid) = next_clip_id {
                if try_nav_clip_id(ctx, state, nid, now_secs, has_unsaved_edits) {
                    return;
                }
            }
        }
        if !modal_blocked && ctx.input(|i| i.key_pressed(Key::Delete)) && !state.modal_fullscreen {
            delete_clip_from_modal(ctx, state, clip.id, next_clip_id, prev_clip_id, now_secs);
            return;
        }
        let mut space_toggled = false;
        if !modal_blocked && ctx.input(|i| i.key_pressed(Key::Space)) {
            state.player_playing = !state.player_playing;
            if let Some(dec) = &state.decoder {
                dec.set_playing(state.player_playing);
            }
            space_toggled = true;
        }
        if space_toggled {
            ctx.data_mut(|d| {
                d.insert_temp(Id::new(("player_hud_active", clip.id)), now_secs);
            });
        }
    }

    let want_fs = state.modal_fullscreen || state.app_fullscreen;
    if state.viewport_fullscreen_applied != want_fs {
        set_active_window_borderless_fullscreen(want_fs);
        state.viewport_fullscreen_applied = want_fs;
    }

    let gain = if state.player_muted { 0.0 } else { state.player_volume };
    let (preload_ready, preload_pct) = state
        .decoder
        .as_ref()
        .map(|d| d.preload_progress())
        .unwrap_or((true, 1.0));
    let scrub_id = Id::new(("trim_scrub_drag", clip_id));
    let player_scrub_id = Id::new(("player_scrub_drag", clip_id));
    let was_scrubbing = ctx.data(|d| d.get_temp::<bool>(scrub_id)).unwrap_or(false)
        || ctx.data(|d| d.get_temp::<bool>(player_scrub_id)).unwrap_or(false);
    let pointer_down = ctx.input(|i| i.pointer.any_down());
    let scrubbing = was_scrubbing && pointer_down;
    let last_scrub_id = Id::new(("player_last_scrub_sent", clip_id));
    if was_scrubbing && !scrubbing {
        let was_sent_scrubbing = ctx.data(|d| d.get_temp::<bool>(last_scrub_id).unwrap_or(false));
        ctx.data_mut(|d| {
            d.insert_temp(scrub_id, false);
            d.insert_temp(player_scrub_id, false);
            d.insert_temp(last_scrub_id, false);
        });
        if let Some(dec) = &state.decoder {
            if was_sent_scrubbing {
                dec.set_scrubbing(false);
                dec.seek(state.player_pos_secs.clamp(0.0, dur));
            }
        }
    }
    if let Some(hp) = &state.hover_preview {
        if let Some((bucket, img)) = hp.take_ready() {
            let tex = ctx.load_texture(
                format!("hover_prev_{clip_id}_{bucket}"),
                img,
                TextureOptions::LINEAR,
            );
            state.hover_preview_cache.retain(|(b, _)| *b != bucket);
            if state.hover_preview_cache.len() >= 64 {
                state.hover_preview_cache.pop_front();
            }
            state.hover_preview_cache.push_back((bucket, tex));
        }
    }
    if let Some(dec) = &state.decoder {
        let medal_zooming = is_medal_theme()
            && !state.modal_fullscreen
            && ctx
                .data(|d| {
                    d.get_temp::<f64>(Id::new((
                        "medal_modal_anim_start",
                        clip.id,
                        state.modal_opened_at.to_bits(),
                    )))
                })
                .is_none_or(|t0| ((now_secs - t0) as f32) < 0.26);
        let prev_scrub = ctx.data(|d| d.get_temp::<bool>(last_scrub_id).unwrap_or(false));
        if prev_scrub != scrubbing {
            ctx.data_mut(|d| d.insert_temp(last_scrub_id, scrubbing));
            dec.set_scrubbing(scrubbing);
        }
        dec.set_audio_gain(gain);
        dec.set_unfocused(!ctx.input(|i| i.focused));
        dec.set_playing(state.player_playing && !scrubbing && !medal_zooming);
        if scrubbing {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        let zc_ok = state
            .player_zc_supported
            .load(std::sync::atomic::Ordering::Acquire);
        let mut got_new_video_frame = false;
        if zc_ok {
            if !preload_ready {
                if let Some(wzc) = dec.take_warmup_zero_copy() {
                    state.player_warmup_zc = Some(wzc);
                }
            }
            if let Some(zc) = dec.take_latest_zero_copy(&mut state.player_frame_seq) {
                state.player_zero_copy = Some(zc);
                state.player_texture = None;
                state.last_player_frame = None;
                got_new_video_frame = true;
            }
        } else if state.player_zero_copy.is_some() || state.player_warmup_zc.is_some() {
            state.player_zero_copy = None;
            state.player_warmup_zc = None;
            dec.set_zero_copy(false);
            dec.seek(state.player_pos_secs);
            ctx.request_repaint();
        }
        if !medal_zooming {
            if let Some(wzc) = state.player_warmup_zc.take() {
                let zc_flag = state.player_zc_supported.clone();
                let warmed_flag = dec.gl_warmed_flag();
                let ctx_cb = ctx.clone();
                let r = Rect::from_min_size(ctx.screen_rect().left_top(), Vec2::splat(2.0));
                ctx.layer_painter(egui::LayerId::new(
                    Order::Background,
                    Id::new("gl_ring_prewarm"),
                ))
                .add(egui::PaintCallback {
                    rect: r,
                    callback: std::sync::Arc::new(eframe::egui_glow::CallbackFn::new(
                        move |_info, painter| {
                            if !crate::gl_interop::prewarm_ring(painter.gl(), &wzc) {
                                zc_flag.store(false, std::sync::atomic::Ordering::Release);
                            }
                            warmed_flag.store(true, std::sync::atomic::Ordering::Release);
                            ctx_cb.request_repaint();
                        },
                    )),
                });
            }
        }
        if !medal_zooming {
        if let Some(nv12) = dec.take_latest_nv12(&mut state.player_frame_seq) {
            got_new_video_frame = true;
            state.player_zero_copy = None;
            state.player_nv12 = Some(nv12);
        } else if let Some(img) = dec.take_latest_frame(&mut state.player_frame_seq) {
            got_new_video_frame = true;
            state.player_zero_copy = None;
            state.player_nv12 = None;
            if let Some(prev_arc) = state.last_player_frame.take() {
                if let Ok(prev_img) = std::sync::Arc::try_unwrap(prev_arc) {
                    dec.recycle_frame_pixels(prev_img.pixels);
                }
            }
            let sz = img.size;
            let arc = std::sync::Arc::new(img);
            let img_data = egui::ImageData::Color(arc.clone());
            let player_tex_opts = if state.player_texture_nearest {
                TextureOptions::NEAREST
            } else {
                TextureOptions::LINEAR
            };
            if let Some(tex) = &mut state.player_texture {
                if tex.size() == sz {
                    tex.set(img_data, player_tex_opts);
                } else {
                    *tex = ctx.load_texture(
                        format!("player_frame_{clip_id}"),
                        img_data,
                        player_tex_opts,
                    );
                }
            } else {
                state.player_texture = Some(ctx.load_texture(
                    format!("player_frame_{clip_id}"),
                    img_data,
                    player_tex_opts,
                ));
            }
            state.last_player_frame = Some(arc);
        }
        }
        if state.player_playing && !scrubbing && preload_ready {
            let vfps_id = Id::new("ui_player_fps_meter");
            let (v_start, v_cnt, v_last) = ctx.data(|d| {
                d.get_temp::<(f64, u32, f32)>(vfps_id)
                    .unwrap_or((now_secs, 0, 0.0))
            });
            let next_cnt = v_cnt + u32::from(got_new_video_frame);
            let v_elapsed = now_secs - v_start;
            if v_elapsed >= 1.0 {
                let vfps = (next_cnt as f64 / v_elapsed) as f32;
                rewind::log::info(
                    "ui",
                    &format!("vsync player_fps={:.1}fps", vfps),
                );
                ctx.data_mut(|d| d.insert_temp(vfps_id, (now_secs, 0_u32, vfps)));
            } else {
                ctx.data_mut(|d| d.insert_temp(vfps_id, (v_start, next_cnt, v_last)));
            }
        }
        if !preload_ready {
            state.player_last_tick = now_secs;
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        } else if !scrubbing && state.player_playing && dur > 0.2 {
            let t_min = state.trim_start_secs.clamp(0.0, dur);
            let t_max = state.trim_end_secs.clamp((t_min + 0.1).min(dur), dur);
            let cur = dec.current_pos_secs().clamp(0.0, dur);
            let dt = (now_secs - state.player_last_tick).clamp(0.0, 0.05) as f32;
            state.player_last_tick = now_secs;
            let seek_id = Id::new(("trim_loop_seek_ts", clip_id));
            let loop_seek_pending_id = Id::new(("trim_loop_seek_t_min", clip_id));
            if cur >= t_min - 0.08 && cur < t_max {
                ctx.data_mut(|d| d.remove_temp::<f32>(loop_seek_pending_id));
                let next_pos = (state.player_pos_secs + dt).clamp(t_min, t_max);
                if (cur - next_pos).abs() > 0.08 {
                    state.player_pos_secs = cur;
                } else {
                    state.player_pos_secs = next_pos;
                }
            } else {
                let already_sought_t_min = cur < t_min - 0.08
                    && ctx
                        .data(|d| d.get_temp::<f32>(loop_seek_pending_id))
                        .is_some_and(|prev| (prev - t_min).abs() < 0.05);
                if !already_sought_t_min {
                    let last_seek = ctx.data(|d| d.get_temp::<f64>(seek_id).unwrap_or(-10.0));
                    if (now_secs - last_seek) > 0.35 {
                        ctx.data_mut(|d| {
                            d.insert_temp(seek_id, now_secs);
                            d.insert_temp(loop_seek_pending_id, t_min);
                        });
                        state.player_pos_secs = t_min;
                        dec.seek(t_min);
                    }
                }
            }
            ctx.request_repaint();
        } else {
            state.player_last_tick = now_secs;
            if state.player_texture.is_none() && state.player_zero_copy.is_none() {
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
            }
        }
    }

    let screen = ctx.screen_rect();
    let modal_thumb = state.get_or_load_thumbnail(ctx, &clip.thumb_path);

    if !state.modal_fullscreen && state.modal_blur_tex.is_none() && !state.is_eco_active() {
        let mut captured: Option<std::sync::Arc<egui::ColorImage>> = None;
        ctx.input(|i| {
            for ev in &i.raw.events {
                if let egui::Event::Screenshot { image, .. } = ev {
                    captured = Some(image.clone());
                    break;
                }
            }
        });
        if let Some(shot) = captured {
            let [sw, sh] = shot.size;
            let medal = is_medal_theme();
            let step = 4;
            let dw = (sw / step).max(1);
            let dh = (sh / step).max(1);
            let mut small = vec![0_u8; dw * dh * 4];
            for y in 0..dh {
                let sy = (y * step).min(sh.saturating_sub(1));
                for x in 0..dw {
                    let sx = (x * step).min(sw.saturating_sub(1));
                    let c = shot.pixels[sy * sw + sx];
                    let off = (y * dw + x) * 4;
                    small[off] = c.r();
                    small[off + 1] = c.g();
                    small[off + 2] = c.b();
                    small[off + 3] = 255;
                }
            }
            if let Some(buf) = image::RgbaImage::from_raw(dw as u32, dh as u32, small) {
                let blurred = image::imageops::fast_blur(&buf, if medal { 0.75 } else { 1.5 });
                let ci = egui::ColorImage::from_rgba_unmultiplied([dw, dh], blurred.as_raw());
                state.modal_blur_tex = Some(ctx.load_texture(
                    "modal_blur_bg",
                    ci,
                    TextureOptions::LINEAR,
                ));
            }
        } else if state.modal_blur_requested_at.is_none() {
            state.modal_blur_requested_at = Some(now_secs);
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
            ctx.request_repaint();
        }
    }

    let modal_anim_id = Id::new(("medal_modal_anim_start", clip.id, state.modal_opened_at.to_bits()));
    let anim_start = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(modal_anim_id, || now_secs));
    let modal_raw = ((now_secs - anim_start) as f32 / 0.22).clamp(0.0, 1.0);
    let modal_t = ease_out_cubic(modal_raw);
    let modal_spring = ease_out_back_subtle(modal_raw);
    if modal_raw < 1.0 {
        ctx.request_repaint();
    }
    let editor_enabled = is_medal_theme() || state.snapshot.config.clip_editor_enabled;
    if !editor_enabled {
        state.modal_editor_open = false;
    }
    let editor_anim = ctx.animate_bool_with_time(
        Id::new(("modal_editor_anim", clip.id, state.modal_opened_at.to_bits())),
        state.modal_editor_open && editor_enabled,
        0.24,
    );
    if editor_anim > 0.002 && editor_anim < 0.998 {
        ctx.request_repaint();
    }
    let editor_t = editor_anim * editor_anim * (3.0 - 2.0 * editor_anim);
    let smooth_pos = state.player_pos_secs;

    let ppp = ctx.pixels_per_point().max(0.1);
    let (native_w, native_h) = state
        .player_texture
        .as_ref()
        .map(|t| {
            let s = t.size();
            (s[0] as f32, s[1] as f32)
        })
        .filter(|(w, h)| *w >= 2.0 && *h >= 2.0)
        .unwrap_or((
            if clip.width > 0 { clip.width as f32 } else { 1920.0 },
            if clip.height > 0 { clip.height as f32 } else { 1080.0 },
        ));
    let native_pts = Vec2::new(native_w / ppp, native_h / ppp);
    let modal_h_pad = if native_pts.x <= screen.width() {
        ((screen.width() - native_pts.x) * 0.5).clamp(0.0, 14.0)
    } else {
        14.0
    };
    let min_modal_w = 760.0_f32.min((screen.width() - 120.0).max(560.0));
    let max_modal_w = if is_medal_theme() {
        screen.width()
    } else {
        (screen.width() - 58.0 - 96.0).max(min_modal_w)
    };
    let modal_w = if native_pts.x <= max_modal_w {
        (native_pts.x + modal_h_pad * 2.0).max(min_modal_w).min(max_modal_w)
    } else {
        (native_pts.x + 28.0)
            .min(max_modal_w)
            .max(min_modal_w)
    };
    let content_w_est = (modal_w - modal_h_pad * 2.0).max(320.0);
    let audio_tracks = state
        .decoder
        .as_ref()
        .map(|d| d.audio_tracks())
        .unwrap_or_default();
    let track_rows = (audio_tracks.len().max(1) as f32) * 30.0;
    let quick_trim_h = if is_medal_theme() { 84.0_f32 } else { 54.0_f32 };
    let editor_h = 108.0 + track_rows;
    let panel_h = quick_trim_h + (editor_h - quick_trim_h) * editor_t;
    let extra_edit_h = (editor_h - quick_trim_h) * editor_t;
    let modal_max_h = (screen.height() - if is_medal_theme() { 24.0 } else { 72.0 }).max(420.0);
    let footer_wrap_extra = if !is_medal_theme() && content_w_est < 710.0 && has_unsaved_edits {
        38.0_f32
    } else {
        0.0_f32
    };
    let chrome_h = if is_medal_theme() { 228.0_f32 } else { 194.0_f32 + footer_wrap_extra };
    let max_vid_h = (modal_max_h - chrome_h - extra_edit_h).max(180.0);
    let video_h_est = native_pts.y.min(max_vid_h).max(180.0);
    let modal_h = (video_h_est + chrome_h + extra_edit_h)
        .min(modal_max_h)
        .max(420.0);
    let modal_center = if is_medal_theme() {
        screen.center()
    } else {
        Pos2::new(
            (screen.left() + 58.0 + screen.right()) * 0.5,
            (screen.top() + 48.0 + screen.bottom()) * 0.5,
        )
    };
    let modal_rect = Rect::from_center_size(modal_center, Vec2::new(modal_w, modal_h));
    let hud_hit_rect = if state.modal_fullscreen {
        screen
    } else {
        Rect::from_min_size(
            Pos2::new(modal_rect.left() + 14.0, modal_rect.top() + 58.0),
            Vec2::new(content_w_est, video_h_est),
        )
    };
    let fs_nav_band = Rect::from_min_max(
        Pos2::new(screen.left(), screen.center().y - 170.0),
        Pos2::new(screen.right(), screen.center().y + 170.0),
    );
    let edge_nav_hover = state.modal_fullscreen
        && ctx.input(|i| {
            i.pointer
                .hover_pos()
                .map(|p| {
                    fs_nav_band.contains(p)
                        && (p.x < screen.left() + 150.0 || p.x > screen.right() - 150.0)
                })
                .unwrap_or(false)
        });

    let hud_id = Id::new(("player_hud_active", clip.id));
    let mut hud_last_active =
        ctx.data_mut(|d| d.get_temp::<f64>(hud_id).unwrap_or(state.modal_opened_at));
    let pointer_moved = ctx.input(|i| {
        let active = i.pointer.delta().length_sq() > 0.5
            || i.pointer.any_pressed()
            || i.pointer.any_released();
        let in_player = i
            .pointer
            .hover_pos()
            .or_else(|| i.pointer.interact_pos())
            .map(|p| hud_hit_rect.contains(p))
            .unwrap_or(false);
        active && in_player
    });
    if pointer_moved {
        hud_last_active = now_secs;
        ctx.data_mut(|d| d.insert_temp(hud_id, hud_last_active));
    }
    let hud_age = (now_secs - hud_last_active).max(0.0) as f32;
    let hud_on = hud_age < 2.0 || edge_nav_hover;
    let hud_alpha = ctx.animate_bool_with_time(
        Id::new(("player_hud_vis", clip.id)),
        hud_on,
        if hud_on { 0.14 } else { 0.30 },
    );
    if hud_on {
        ctx.request_repaint_after(std::time::Duration::from_secs_f32(
            (2.0 - hud_age).max(0.016),
        ));
    }
    if hud_alpha > 0.01 && hud_alpha < 0.99 {
        ctx.request_repaint();
    }

    if state.modal_fullscreen {
        let (pl, pt, pr, pb) = rewind::win_ffi::fullscreen_pad_px();
        let fs_screen = Rect::from_min_max(
            Pos2::new(screen.left() + (pl as f32) / ppp, screen.top() + (pt as f32) / ppp),
            Pos2::new(
                (screen.right() - (pr as f32) / ppp).max(screen.left() + 1.0),
                (screen.bottom() - (pb as f32) / ppp).max(screen.top() + 1.0),
            ),
        );
        egui::Area::new(Id::new("clip_modal_fullscreen_overlay"))
            .order(Order::Foreground)
            .constrain(false)
            .fixed_pos(screen.left_top())
            .show(ctx, |ui| {
                ui.set_min_size(screen.size());
                ui.set_max_size(screen.size());
                ui.painter().rect_filled(screen, Rounding::ZERO, Color32::BLACK);

                let vid_ar = if let Some(t) = &state.player_texture {
                    let [tw, th] = t.size();
                    (tw.max(1) as f32) / (th.max(1) as f32)
                } else if clip.width > 0 && clip.height > 0 {
                    (clip.width as f32) / (clip.height as f32)
                } else {
                    16.0 / 9.0
                };
                let stretch_16_9 = state.snapshot.config.stretch_clips_16_9;
                let scr_ar = fs_screen.width().max(1.0) / fs_screen.height().max(1.0);
                let vid_sz = if vid_ar > scr_ar {
                    Vec2::new(fs_screen.width(), fs_screen.width() / vid_ar)
                } else {
                    Vec2::new(fs_screen.height() * vid_ar, fs_screen.height())
                };
                let (video_rect, want_nearest) = if let Some(zc) = &state.player_zero_copy {
                    preview_fit_and_filter(fs_screen, zc.width as usize, zc.height as usize, ppp, stretch_16_9)
                } else if let Some(nv12) = &state.player_nv12 {
                    preview_fit_and_filter(fs_screen, nv12.width as usize, nv12.height as usize, ppp, stretch_16_9)
                } else if let Some(ptex) = &state.player_texture {
                    let [tw, th] = ptex.size();
                    preview_fit_and_filter(fs_screen, tw, th, ppp, stretch_16_9)
                } else {
                    (snap_rect_to_pixels(Rect::from_center_size(fs_screen.center(), vid_sz), ppp), false)
                };
                if !state.player_zc_supported.load(std::sync::atomic::Ordering::Acquire) {
                    if let Some(dec) = &state.decoder {
                        let eco_cap = if state.is_eco_active() { 1920 } else { 3840 };
                        let tw = (((video_rect.width() * ppp).ceil() as u32).div_ceil(64) * 64)
                            .clamp(256, eco_cap);
                        let th = (((video_rect.height() * ppp).ceil() as u32).div_ceil(64) * 64)
                            .clamp(144, eco_cap);
                        if tw.abs_diff(state.player_last_target_dims.0) >= 64
                            || th.abs_diff(state.player_last_target_dims.1) >= 64
                        {
                            state.player_last_target_dims = (tw, th);
                            dec.set_target_dims(tw, th);
                        }
                    }
                }
                if let Some(ptex) = &mut state.player_texture {
                    if want_nearest != state.player_texture_nearest {
                        state.player_texture_nearest = want_nearest;
                        if let Some(arc) = &state.last_player_frame {
                            ptex.set(
                                egui::ImageData::Color(arc.clone()),
                                if want_nearest {
                                    TextureOptions::NEAREST
                                } else {
                                    TextureOptions::LINEAR
                                },
                            );
                        }
                    }
                }
                if state.player_zc_supported.load(std::sync::atomic::Ordering::Acquire)
                    && state.player_zero_copy.is_some()
                {
                    let zc = state.player_zero_copy.clone().unwrap();
                    let zc_flag = state.player_zc_supported.clone();
                    let cb = egui::PaintCallback {
                        rect: video_rect,
                        callback: std::sync::Arc::new(eframe::egui_glow::CallbackFn::new(
                            move |info, painter| {
                                if !crate::gl_interop::paint_dx11_frame(painter.gl(), &info, &zc, want_nearest, 0.0) {
                                    zc_flag.store(false, std::sync::atomic::Ordering::Release);
                                }
                            },
                        )),
                    };
                    ui.painter().add(cb);
                } else if let Some(nv12) = state.player_nv12.clone() {
                    let cb = egui::PaintCallback {
                        rect: video_rect,
                        callback: std::sync::Arc::new(eframe::egui_glow::CallbackFn::new(
                            move |info, painter| {
                                crate::gl_interop::paint_nv12_frame(painter.gl(), &info, &nv12, want_nearest, 0.0);
                            },
                        )),
                    };
                    ui.painter().add(cb);
                } else if let Some(tex) = state.player_texture.as_ref().or(modal_thumb.as_ref()) {
                    ui.painter().image(
                        tex.id(),
                        video_rect,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                } else {
                    paint_empty_thumb_surface(ui.painter(), video_rect, Rounding::ZERO);
                }

                if !preload_ready {
                    paint_preload_overlay(ui.painter(), video_rect, preload_pct, ac);
                }

                render_player_controls_overlay(ui, state, fs_screen, video_rect, dur, ac, hud_alpha);
                if hud_alpha > 0.01 && !modal_blocked {
                    let btn = Vec2::new(36.0, 52.0);
                    let cy = fs_screen.center().y;
                    let left_rect =
                        Rect::from_center_size(Pos2::new(fs_screen.left() + 14.0, cy), btn)
                            .intersect(fs_screen);
                    let right_rect =
                        Rect::from_center_size(Pos2::new(fs_screen.right() - 14.0, cy), btn)
                            .intersect(fs_screen);
                    let prev_tip = tr_ui("Previous clip").to_owned();
                    let next_tip = tr_ui("Next clip").to_owned();
                    if nav_chevron_button_at(
                        ui,
                        "fs_nav_prev",
                        left_rect,
                        false,
                        &prev_tip,
                        prev_clip_id.is_some(),
                        hud_alpha,
                        fs_screen,
                    ) {
                        if let Some(pid) = prev_clip_id {
                            let _ = try_nav_clip_id(ctx, state, pid, now_secs, has_unsaved_edits);
                        }
                    }
                    if nav_chevron_button_at(
                        ui,
                        "fs_nav_next",
                        right_rect,
                        true,
                        &next_tip,
                        next_clip_id.is_some(),
                        hud_alpha,
                        fs_screen,
                    ) {
                        if let Some(nid) = next_clip_id {
                            let _ = try_nav_clip_id(ctx, state, nid, now_secs, has_unsaved_edits);
                        }
                    }
                }
            });
        return;
    }

    if is_medal_theme() {
        let now_unix = rewind::win_ffi::unix_now_secs();
        let mut should_close = false;
        let mut deleted_in_modal = false;
        let overlay_rect = Rect::from_min_max(
            Pos2::new(screen.left() + 56.0, screen.top() + 44.0),
            screen.right_bottom(),
        );
        let sidebar_w = 344.0_f32.min((overlay_rect.width() * 0.30).max(296.0));
        let left_rect = Rect::from_min_max(
            overlay_rect.left_top(),
            Pos2::new(overlay_rect.right() - sidebar_w, overlay_rect.bottom()),
        );
        let right_rect = Rect::from_min_max(
            Pos2::new(left_rect.right(), overlay_rect.top()),
            overlay_rect.right_bottom(),
        );
        let track_rows = (audio_tracks.len().min(3) as f32) * 26.0;
        let tl_extra = (136.0 + track_rows) * editor_t;
        let avail_w = (left_rect.width() - 140.0).max(320.0);
        let avail_h = (left_rect.height() - 102.0 - tl_extra).max(200.0);
        let target_w = avail_w.min(avail_h * (16.0 / 9.0));
        let target_h = target_w * (9.0 / 16.0);
        let top_pad = ((left_rect.height() - target_h - 62.0 - tl_extra) * 0.44).max(18.0);
        let video_box = Rect::from_min_size(
            Pos2::new(
                left_rect.center().x - target_w * 0.5,
                left_rect.top() + top_pad,
            ),
            Vec2::new(target_w, target_h),
        );

        let origin_rect = ctx.data(|d| d.get_temp::<Rect>(Id::new("medal_modal_origin_rect")));
        let anim_video_box = if let Some(src) = origin_rect {
            Rect::from_min_max(
                Pos2::new(
                    src.left() + (video_box.left() - src.left()) * modal_spring,
                    src.top() + (video_box.top() - src.top()) * modal_spring,
                ),
                Pos2::new(
                    src.right() + (video_box.right() - src.right()) * modal_spring,
                    src.bottom() + (video_box.bottom() - src.bottom()) * modal_spring,
                ),
            )
        } else {
            let scale = 0.92 + 0.08 * modal_spring;
            Rect::from_center_size(video_box.center(), video_box.size() * scale)
        };
        let slide_x = (1.0 - modal_spring) * sidebar_w;
        let anim_right_rect = right_rect.translate(Vec2::new(slide_x, 0.0));
        let side_alpha = ((modal_t - 0.06) / 0.94).clamp(0.0, 1.0);
        let controls_alpha = ((modal_t - 0.25) / 0.75).clamp(0.0, 1.0);
        let below_alpha = ((modal_t - 0.30) / 0.70).clamp(0.0, 1.0);

        egui::Area::new(Id::new("clip_modal_overlay"))
            .order(Order::Foreground)
            .constrain(false)
            .fixed_pos(overlay_rect.left_top())
            .show(ctx, |ui| {
                ui.set_min_size(overlay_rect.size());
                ui.set_max_size(overlay_rect.size());
                let bg_resp = ui.allocate_rect(overlay_rect, Sense::click());

                if let Some(blur_tex) = &state.modal_blur_tex {
                    let sw = screen.width().max(1.0);
                    let sh = screen.height().max(1.0);
                    let uv = Rect::from_min_max(
                        Pos2::new(
                            ((overlay_rect.left() - screen.left()) / sw).clamp(0.0, 1.0),
                            ((overlay_rect.top() - screen.top()) / sh).clamp(0.0, 1.0),
                        ),
                        Pos2::new(
                            ((overlay_rect.right() - screen.left()) / sw).clamp(0.0, 1.0),
                            ((overlay_rect.bottom() - screen.top()) / sh).clamp(0.0, 1.0),
                        ),
                    );
                    ui.painter().image(
                        blur_tex.id(),
                        overlay_rect,
                        uv,
                        Color32::WHITE,
                    );
                }
                ui.painter().rect_filled(
                    overlay_rect,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(6, 6, 8, (186.0 * modal_t) as u8),
                );
                ui.painter().rect_filled(
                    anim_right_rect,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(17, 17, 19, (255.0 * side_alpha) as u8),
                );
                ui.painter().line_segment(
                    [anim_right_rect.left_top(), anim_right_rect.left_bottom()],
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(34, 34, 38, (255.0 * side_alpha) as u8)),
                );

                let video_shadow = Shadow {
                    offset: Vec2::new(0.0, 14.0),
                    blur: 36.0,
                    spread: 2.0,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, (175.0 * modal_t) as u8),
                };
                ui.painter().add(video_shadow.as_shape(anim_video_box, Rounding::same(6.0)));
                ui.painter().rect_filled(anim_video_box, Rounding::same(6.0), Color32::BLACK);

                let mut controls_bounds = anim_video_box;
                let tex_sz_opt = state
                    .player_zero_copy
                    .as_ref()
                    .map(|z| [z.width as usize, z.height as usize])
                    .or_else(|| {
                        state
                            .player_nv12
                            .as_ref()
                            .map(|n| [n.width as usize, n.height as usize])
                    })
                    .or_else(|| {
                        state
                            .player_texture
                            .as_ref()
                            .or(modal_thumb.as_ref())
                            .map(|t| t.size())
                    });
                if let Some(sz) = tex_sz_opt {
                    let (final_fit_rect, _) = preview_fit_and_filter(
                        video_box,
                        sz[0],
                        sz[1],
                        ppp,
                        state.snapshot.config.stretch_clips_16_9,
                    );
                    let (fit_rect, want_nearest) = preview_fit_and_filter(
                        anim_video_box,
                        sz[0],
                        sz[1],
                        ppp,
                        state.snapshot.config.stretch_clips_16_9,
                    );
                    if !state
                        .player_zc_supported
                        .load(std::sync::atomic::Ordering::Acquire)
                    {
                        if let Some(dec) = &state.decoder {
                            let eco_cap = if state.is_eco_active() { 1920 } else { 3840 };
                            let tw = (((final_fit_rect.width() * ppp).ceil() as u32).div_ceil(64) * 64)
                                .clamp(256, eco_cap);
                            let th = (((final_fit_rect.height() * ppp).ceil() as u32).div_ceil(64) * 64)
                                .clamp(144, eco_cap);
                            if tw.abs_diff(state.player_last_target_dims.0) >= 64
                                || th.abs_diff(state.player_last_target_dims.1) >= 64
                            {
                                state.player_last_target_dims = (tw, th);
                                dec.set_target_dims(tw, th);
                            }
                        }
                    }
                    if let Some(ptex) = &mut state.player_texture {
                        if want_nearest != state.player_texture_nearest {
                            state.player_texture_nearest = want_nearest;
                            if let Some(arc) = &state.last_player_frame {
                                ptex.set(
                                    egui::ImageData::Color(arc.clone()),
                                    if want_nearest {
                                        TextureOptions::NEAREST
                                    } else {
                                        TextureOptions::LINEAR
                                    },
                                );
                            }
                        }
                    }
                    controls_bounds = fit_rect;
                    if state
                        .player_zc_supported
                        .load(std::sync::atomic::Ordering::Acquire)
                        && state.player_zero_copy.is_some()
                    {
                        let zc = state.player_zero_copy.clone().unwrap();
                        let zc_flag = state.player_zc_supported.clone();
                        let radius_px = 6.0_f32 * ppp;
                        let cb = egui::PaintCallback {
                            rect: fit_rect,
                            callback: std::sync::Arc::new(
                                eframe::egui_glow::CallbackFn::new(
                                    move |info, painter| {
                                        if !crate::gl_interop::paint_dx11_frame(
                                            painter.gl(),
                                            &info,
                                            &zc,
                                            want_nearest,
                                            radius_px,
                                        ) {
                                            zc_flag.store(
                                                false,
                                                std::sync::atomic::Ordering::Release,
                                            );
                                        }
                                    },
                                ),
                            ),
                        };
                        ui.painter().add(cb);
                    } else if let Some(nv12) = state.player_nv12.clone() {
                        let radius_px = 6.0_f32 * ppp;
                        let cb = egui::PaintCallback {
                            rect: fit_rect,
                            callback: std::sync::Arc::new(
                                eframe::egui_glow::CallbackFn::new(
                                    move |info, painter| {
                                        crate::gl_interop::paint_nv12_frame(
                                            painter.gl(),
                                            &info,
                                            &nv12,
                                            want_nearest,
                                            radius_px,
                                        );
                                    },
                                ),
                            ),
                        };
                        ui.painter().add(cb);
                    } else if let Some(tex) =
                        state.player_texture.as_ref().or(modal_thumb.as_ref())
                    {
                        paint_rounded_image(
                            ui.painter(),
                            tex.id(),
                            fit_rect,
                            Rounding::same(6.0),
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                } else {
                    paint_empty_thumb_surface(ui.painter(), anim_video_box, Rounding::same(6.0));
                }
                ui.painter().rect_stroke(
                    controls_bounds,
                    Rounding::same(6.0),
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 22)),
                );

                if !preload_ready {
                    paint_preload_overlay(ui.painter(), controls_bounds, preload_pct, ac);
                }

                let mut overlay_ui =
                    ui.new_child(egui::UiBuilder::new().max_rect(controls_bounds));
                render_player_controls_overlay(
                    &mut overlay_ui,
                    state,
                    controls_bounds,
                    controls_bounds,
                    dur,
                    ac,
                    hud_alpha * controls_alpha,
                );

                let m_prev_r = Rect::from_center_size(
                    Pos2::new(left_rect.left() + 26.0, video_box.center().y),
                    Vec2::new(36.0, 52.0),
                );
                let m_next_r = Rect::from_center_size(
                    Pos2::new(left_rect.right() - 26.0, video_box.center().y),
                    Vec2::new(36.0, 52.0),
                );
                let prev_tip = tr_ui("Previous clip").to_owned();
                let next_tip = tr_ui("Next clip").to_owned();
                if nav_chevron_button_at(
                    ui,
                    "medal_modal_nav_prev",
                    m_prev_r,
                    false,
                    &prev_tip,
                    prev_clip_id.is_some(),
                    controls_alpha,
                    screen,
                ) && !modal_blocked
                {
                    if let Some(pid) = prev_clip_id {
                        let _ = try_nav_clip_id(ctx, state, pid, now_secs, has_unsaved_edits);
                    }
                }
                if nav_chevron_button_at(
                    ui,
                    "medal_modal_nav_next",
                    m_next_r,
                    true,
                    &next_tip,
                    next_clip_id.is_some(),
                    controls_alpha,
                    screen,
                ) && !modal_blocked
                {
                    if let Some(nid) = next_clip_id {
                        let _ = try_nav_clip_id(ctx, state, nid, now_secs, has_unsaved_edits);
                    }
                }

                let below_rect = Rect::from_min_max(
                    Pos2::new(video_box.left(), video_box.bottom() + 12.0),
                    Pos2::new(video_box.right(), (left_rect.bottom() - 12.0).max(video_box.bottom() + 54.0)),
                );
                let mut below_ui = ui.new_child(egui::UiBuilder::new().max_rect(below_rect));
                below_ui.set_opacity(below_alpha);
                below_ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let ed_on = state.modal_editor_open;
                        let ed_bg = if ed_on { Color32::from_rgb(42, 42, 48) } else { Color32::from_rgb(28, 28, 32) };
                        let ed_border = if ed_on { Color32::from_rgb(90, 90, 100) } else { Color32::from_rgb(46, 46, 52) };
                        if modal_action_pill_sized(
                            ui,
                            UiIcon::Edit,
                            if ed_on { "Close Editor" } else { "Open in Editor" },
                            text_primary(),
                            ed_bg,
                            ed_border,
                            text_primary(),
                            true,
                            None,
                            None,
                        ) {
                            state.modal_editor_open = !state.modal_editor_open;
                        }

                        let is_trimmed = state.trim_start_secs > 0.05 || (dur - state.trim_end_secs) > 0.05;
                        let show_save = is_trimmed
                            || !state.edit_muted_tracks.is_empty()
                            || !state.edit_track_volumes.is_empty()
                            || state.edit_solo_track.is_some()
                            || !state.edit_cut_ranges.is_empty()
                            || !state.edit_audio_mute_ranges.is_empty()
                            || !state.edit_split_points.is_empty()
                            || !state.edit_audio_split_points.is_empty();
                        let save_vis = ui.ctx().animate_bool_with_time(
                            Id::new(("medal_save_trim_vis", clip.id, state.modal_opened_at.to_bits())),
                            show_save,
                            0.16,
                        );
                        if save_vis > 0.02 {
                            let save_fg = Color32::from_rgb(14, 18, 26);
                            let can_save = save_vis > 0.5;
                            ui.scope(|ui| {
                                ui.multiply_opacity(save_vis);
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if modal_action_pill_sized(
                                    ui,
                                    UiIcon::Library,
                                    tr_ui("Save Trim"),
                                    save_fg,
                                    Color32::WHITE,
                                    Color32::TRANSPARENT,
                                    save_fg,
                                    can_save,
                                    None,
                                    None,
                                ) {
                                    let track_cnt = audio_tracks.len();
                                    state.dispatch_ipc(
                                        IpcRequest::TrimClip {
                                            id: clip.id,
                                            start_secs: state.trim_start_secs,
                                            end_secs: state.trim_end_secs,
                                            vertical_9_16: false,
                                            overwrite: false,
                                            muted_audio_tracks: state.effective_muted_tracks(track_cnt),
                                            cut_ranges: state.edit_cut_ranges.clone(),
                                            audio_mute_ranges: state.edit_audio_mute_ranges.clone(),
                                            track_volumes: state.active_stem_gains_vec(track_cnt),
                                        },
                                        now_secs,
                                    );
                                    state.close_clip_modal();
                                }
                                if modal_action_pill_sized(
                                    ui,
                                    UiIcon::Check,
                                    tr_ui("Save & Replace"),
                                    save_fg,
                                    Color32::WHITE,
                                    Color32::TRANSPARENT,
                                    save_fg,
                                    can_save,
                                    None,
                                    Some(134.0),
                                ) {
                                    state.trim_replace_confirm = Some(clip.id);
                                }
                            });
                        }
                    });

                    if editor_t > 0.01 {
                        let ed_alpha = ((editor_t - 0.10) / 0.90).clamp(0.0, 1.0);
                        ui.scope(|ui| {
                            ui.set_opacity(ed_alpha);
                            ui.spacing_mut().item_spacing.y = 6.0;
                            let mut edit_changed = false;
                            let vid_segs = compute_timeline_segments(
                                state.trim_start_secs,
                                state.trim_end_secs,
                                &state.edit_cut_ranges,
                                &state.edit_split_points,
                            );
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let ph = state.player_pos_secs.clamp(0.0, dur);
                                let can_split = if let Some((_, ss, se)) = state.edit_selected_aud_seg {
                                    ph > ss + 0.15 && ph < se - 0.15
                                } else {
                                    vid_segs.iter().any(|&(s, e)| ph > s + 0.15 && ph < e - 0.15)
                                };
                                if modal_action_pill_ex(
                                    ui,
                                    UiIcon::Scissors,
                                    "Split",
                                    if can_split { text_primary() } else { text_dim() },
                                    Color32::from_rgb(28, 28, 32),
                                    Color32::from_rgb(46, 46, 52),
                                    if can_split { Color32::from_rgb(163, 230, 53) } else { text_dim() },
                                    can_split,
                                    Some("Split clip at playhead"),
                                ) {
                                    if let Some((ti, _, _)) = state.edit_selected_aud_seg {
                                        state.edit_audio_split_points.push((ti, ph));
                                        state.edit_selected_aud_seg = None;
                                    } else {
                                        state.edit_split_points.push(ph);
                                        state.edit_selected_vid_seg = None;
                                    }
                                }
                                let can_del_vid = state.edit_selected_vid_seg.is_some() && vid_segs.len() > 1;
                                if modal_action_pill_ex(
                                    ui,
                                    UiIcon::Trash,
                                    "Delete Segment",
                                    if can_del_vid { text_primary() } else { text_dim() },
                                    Color32::from_rgb(28, 28, 32),
                                    Color32::from_rgb(46, 46, 52),
                                    if can_del_vid { Color32::from_rgb(244, 63, 94) } else { text_dim() },
                                    can_del_vid,
                                    Some("Click a segment below, then Delete Segment"),
                                ) {
                                    if let Some((ss, se)) = state.edit_selected_vid_seg.take() {
                                        state.edit_cut_ranges.push((ss, se));
                                        edit_changed = true;
                                    }
                                }
                                let seg_sel_muted = if let Some((ti, ss, se)) = state.edit_selected_aud_seg {
                                    state.edit_audio_mute_ranges.iter().any(|&(mt, ms, me)| {
                                        mt == ti && ms.min(me) < se - 0.05 && ms.max(me) > ss + 0.05
                                    })
                                } else if let Some((ss, se)) = state.edit_selected_vid_seg {
                                    !audio_tracks.is_empty()
                                        && audio_tracks.iter().all(|tr| {
                                            state.edit_audio_mute_ranges.iter().any(|&(mt, ms, me)| {
                                                mt == tr.track_idx && ms.min(me) < se - 0.05 && ms.max(me) > ss + 0.05
                                            })
                                        })
                                } else {
                                    false
                                };
                                let can_mute_seg = state.edit_selected_aud_seg.is_some()
                                    || (state.edit_selected_vid_seg.is_some() && !audio_tracks.is_empty());
                                if modal_action_pill_ex(
                                    ui,
                                    UiIcon::Speaker,
                                    if seg_sel_muted { "Unmute Segment" } else { "Mute Segment" },
                                    if can_mute_seg { text_primary() } else { text_dim() },
                                    Color32::from_rgb(28, 28, 32),
                                    Color32::from_rgb(46, 46, 52),
                                    if can_mute_seg { Color32::from_rgb(163, 230, 53) } else { text_dim() },
                                    can_mute_seg,
                                    Some("Click a split clip or audio segment below, then Mute Segment"),
                                ) {
                                    let unmute_range = |ranges: &mut Vec<(usize, f32, f32)>, target_ti: usize, ss: f32, se: f32| {
                                        let mut next = Vec::with_capacity(ranges.len());
                                        for (mt, ms, me) in ranges.drain(..) {
                                            let lo = ms.min(me);
                                            let hi = ms.max(me);
                                            if mt != target_ti || hi <= ss + 0.05 || lo >= se - 0.05 {
                                                next.push((mt, ms, me));
                                            } else {
                                                if lo + 0.05 < ss {
                                                    next.push((mt, lo, ss));
                                                }
                                                if hi > se + 0.05 {
                                                    next.push((mt, se, hi));
                                                }
                                            }
                                        }
                                        *ranges = next;
                                    };
                                    if let Some((ti, ss, se)) = state.edit_selected_aud_seg {
                                        if seg_sel_muted {
                                            unmute_range(&mut state.edit_audio_mute_ranges, ti, ss, se);
                                        } else {
                                            state.edit_audio_mute_ranges.push((ti, ss, se));
                                        }
                                        edit_changed = true;
                                    } else if let Some((ss, se)) = state.edit_selected_vid_seg {
                                        if seg_sel_muted {
                                            for tr in &audio_tracks {
                                                unmute_range(&mut state.edit_audio_mute_ranges, tr.track_idx, ss, se);
                                            }
                                        } else {
                                            for tr in &audio_tracks {
                                                let exists = state.edit_audio_mute_ranges.iter().any(|&(mt, ms, me)| {
                                                    mt == tr.track_idx && ms.min(me) < se - 0.05 && ms.max(me) > ss + 0.05
                                                });
                                                if !exists {
                                                    state.edit_audio_mute_ranges.push((tr.track_idx, ss, se));
                                                }
                                            }
                                        }
                                        edit_changed = true;
                                    }
                                }

                                let has_any = !state.edit_split_points.is_empty()
                                    || !state.edit_cut_ranges.is_empty()
                                    || !state.edit_audio_split_points.is_empty()
                                    || !state.edit_audio_mute_ranges.is_empty()
                                    || !state.edit_muted_tracks.is_empty()
                                    || !state.edit_track_volumes.is_empty()
                                    || state.edit_solo_track.is_some();
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let span_s = (state.trim_end_secs - state.trim_start_secs).max(0.1);
                                    ui.label(
                                        RichText::new(format!(
                                            "{} - {}  ({span_s:.1}s)",
                                            format_m_ss(state.trim_start_secs),
                                            format_m_ss(state.trim_end_secs)
                                        ))
                                        .font(FontId::monospace(11.0))
                                        .color(text_muted()),
                                    );
                                    if has_any
                                        && modal_action_pill_sized(
                                            ui,
                                            UiIcon::Close,
                                            "Reset",
                                            text_muted(),
                                            Color32::from_rgb(28, 28, 32),
                                            Color32::from_rgb(46, 46, 52),
                                            text_muted(),
                                            true,
                                            None,
                                            None,
                                        )
                                    {
                                        state.edit_split_points.clear();
                                        state.edit_cut_ranges.clear();
                                        state.edit_audio_split_points.clear();
                                        state.edit_audio_mute_ranges.clear();
                                        state.edit_muted_tracks.clear();
                                        state.edit_track_volumes.clear();
                                        state.edit_solo_track = None;
                                        state.edit_selected_vid_seg = None;
                                        state.edit_selected_aud_seg = None;
                                        edit_changed = true;
                                    }
                                });
                            });

                            let track_lbl_w = 86.0_f32;
                            let track_gap = 6.0_f32;
                            let total_w = ui.available_width().max(240.0);
                            let track_w = (total_w - track_lbl_w - track_gap).max(120.0);
                            let handle_w = 10.0_f32;

                            let (ruler_r, ruler_resp) = ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = track_gap;
                                ui.allocate_exact_size(Vec2::new(track_lbl_w, 18.0), Sense::hover());
                                ui.allocate_exact_size(Vec2::new(track_w, 18.0), Sense::click_and_drag())
                            }).inner;

                            let (tl_rect, _) = ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = track_gap;
                                let (clip_lbl_r, _) = ui.allocate_exact_size(Vec2::new(track_lbl_w, 44.0), Sense::hover());
                                ui.painter().rect_filled(clip_lbl_r, Rounding::same(5.0), Color32::from_rgb(26, 26, 30));
                                let sc_r = Rect::from_center_size(Pos2::new(clip_lbl_r.left() + 12.0, clip_lbl_r.center().y), Vec2::splat(12.0));
                                paint_icon(ui.painter(), sc_r, UiIcon::Scissors, Color32::from_rgb(163, 230, 53));
                                ui.painter().text(
                                    Pos2::new(sc_r.right() + 6.0, clip_lbl_r.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    tr_ui("Clip"),
                                    FontId::proportional(11.0),
                                    text_primary(),
                                );
                                ui.allocate_exact_size(Vec2::new(track_w, 44.0), Sense::hover())
                            }).inner;

                            let inner_left = tl_rect.left() + handle_w * 0.5;
                            let inner_right = tl_rect.right() - handle_w * 0.5;
                            let inner_w = (inner_right - inner_left).max(1.0);

                            if (ruler_resp.clicked() || ruler_resp.dragged()) && ruler_resp.interact_pointer_pos().is_some() {
                                if let Some(pos) = ruler_resp.interact_pointer_pos() {
                                    let t = (((pos.x - inner_left) / inner_w).clamp(0.0, 1.0)) * dur;
                                    let clamped = t.clamp(state.trim_start_secs, state.trim_end_secs);
                                    state.player_pos_secs = clamped;
                                    ctx.data_mut(|d| d.insert_temp(scrub_id, true));
                                    if let Some(dec) = &state.decoder {
                                        dec.seek(clamped);
                                    }
                                }
                            }
                            let _ = ruler_resp.on_hover_cursor(CursorIcon::PointingHand);
                            let step_secs = if dur <= 30.0 {
                                2.0_f32
                            } else if dur <= 90.0 {
                                5.0_f32
                            } else if dur <= 300.0 {
                                15.0_f32
                            } else {
                                30.0_f32
                            };
                            let mut t_tick = 0.0_f32;
                            while t_tick <= dur + 0.01 {
                                let tx = inner_left + (t_tick / dur).clamp(0.0, 1.0) * inner_w;
                                ui.painter().text(
                                    Pos2::new(tx, ruler_r.top() + 1.0),
                                    egui::Align2::LEFT_TOP,
                                    format_m_ss(t_tick),
                                    FontId::proportional(10.0),
                                    text_muted(),
                                );
                                ui.painter().line_segment(
                                    [Pos2::new(tx, ruler_r.bottom() - 4.0), Pos2::new(tx, ruler_r.bottom())],
                                    Stroke::new(1.0_f32, Color32::from_rgb(80, 80, 88)),
                                );
                                t_tick += step_secs;
                            }
                            let r_ph_x = inner_left + ((smooth_pos / dur).clamp(0.0, 1.0)) * inner_w;
                            ui.painter().rect_filled(
                                Rect::from_center_size(Pos2::new(r_ph_x, ruler_r.bottom() - 4.0), Vec2::new(7.0, 9.0)),
                                Rounding::same(2.5),
                                Color32::from_rgb(163, 230, 53),
                            );

                            ui.painter().rect_filled(tl_rect, Rounding::same(6.0), Color32::from_rgb(20, 20, 23));
                            let need_load = state.filmstrip_clip != Some(clip.id)
                                || state.filmstrip_path.as_deref() != Some(clip.file_path.as_str());
                            if need_load {
                                state.filmstrip_clip = Some(clip.id);
                                state.filmstrip_path = Some(clip.file_path.clone());
                                state.filmstrip_tex.clear();
                                let (tx, rx) = std::sync::mpsc::channel();
                                state.filmstrip_rx = Some(rx);
                                let strip_path = clip.file_path.clone();
                                let strip_dur = dur;
                                std::thread::spawn(move || {
                                    rewind::player::extract_filmstrip_stream(
                                        std::path::Path::new(&strip_path),
                                        strip_dur,
                                        12,
                                        112,
                                        |w, h, rgba| tx.send((w, h, rgba)).is_ok(),
                                    );
                                });
                            }
                            if let Some(rx) = &state.filmstrip_rx {
                                let mut disconnected = false;
                                loop {
                                    match rx.try_recv() {
                                        Ok((w, h, rgba)) => {
                                            let fi = state.filmstrip_tex.len();
                                            let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                                            let tex = ui.ctx().load_texture(format!("filmstrip_{}_{}", clip.id, fi), img, egui::TextureOptions::LINEAR);
                                            state.filmstrip_tex.push(tex);
                                        }
                                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                            disconnected = true;
                                            break;
                                        }
                                    }
                                }
                                if disconnected {
                                    state.filmstrip_rx = None;
                                } else {
                                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
                                }
                            }
                            if !state.filmstrip_tex.is_empty() {
                                let painter = ui.painter().with_clip_rect(tl_rect);
                                let n = state.filmstrip_tex.len();
                                let tile_h = tl_rect.height();
                                let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                                let mut x = tl_rect.left();
                                let mut idx = 0;
                                while x < tl_rect.right() - 0.5 {
                                    let tex = &state.filmstrip_tex[idx.min(n - 1)];
                                    let sz = tex.size();
                                    let aspect = if sz[1] > 0 { sz[0] as f32 / sz[1] as f32 } else { 16.0 / 9.0 };
                                    let tile_w = (tile_h * aspect).max(24.0);
                                    painter.image(tex.id(), Rect::from_min_size(Pos2::new(x, tl_rect.top()), Vec2::new(tile_w + 0.5, tile_h)), uv, Color32::WHITE);
                                    x += tile_w;
                                    idx += 1;
                                }
                            }

                            for &(cs, ce) in &state.edit_cut_ranges {
                                let cx0 = inner_left + ((cs / dur).clamp(0.0, 1.0)) * inner_w;
                                let cx1 = inner_left + ((ce / dur).clamp(0.0, 1.0)) * inner_w;
                                if cx1 > cx0 {
                                    ui.painter().rect_filled(
                                        Rect::from_min_max(Pos2::new(cx0, tl_rect.top()), Pos2::new(cx1, tl_rect.bottom())),
                                        Rounding::ZERO,
                                        Color32::from_rgb(14, 14, 16),
                                    );
                                }
                            }

                            let seg_gap = if vid_segs.len() > 1 { 4.0_f32 } else { 0.0 };
                            for (seg_idx, &(ss, se)) in vid_segs.iter().enumerate() {
                                let x0 = inner_left + ((ss / dur).clamp(0.0, 1.0)) * inner_w + if seg_idx > 0 { seg_gap * 0.5 } else { 0.0 };
                                let x1 = inner_left + ((se / dur).clamp(0.0, 1.0)) * inner_w - if seg_idx + 1 < vid_segs.len() { seg_gap * 0.5 } else { 0.0 };
                                if x1 <= x0 + 2.0 {
                                    continue;
                                }
                                if seg_idx > 0 {
                                    let sx = inner_left + ((ss / dur).clamp(0.0, 1.0)) * inner_w;
                                    ui.painter().rect_filled(
                                        Rect::from_center_size(Pos2::new(sx, tl_rect.center().y), Vec2::new(4.0, tl_rect.height())),
                                        Rounding::ZERO,
                                        Color32::from_rgb(10, 10, 12),
                                    );
                                    ui.painter().line_segment(
                                        [Pos2::new(sx, tl_rect.top() + 1.0), Pos2::new(sx, tl_rect.bottom() - 1.0)],
                                        Stroke::new(1.5_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 195)),
                                    );
                                }
                                let seg_r = Rect::from_min_max(Pos2::new(x0, tl_rect.top() + 1.0), Pos2::new(x1, tl_rect.bottom() - 1.0));
                                let is_sel = state
                                    .edit_selected_vid_seg
                                    .map(|(a, b)| (a - ss).abs() < 0.05 && (b - se).abs() < 0.05)
                                    .unwrap_or(false);
                                if is_sel {
                                    ui.painter().rect_stroke(
                                        seg_r,
                                        Rounding::same(4.0),
                                        Stroke::new(2.0_f32, Color32::from_rgb(163, 230, 53)),
                                    );
                                } else if vid_segs.len() > 1 {
                                    ui.painter().rect_stroke(
                                        seg_r,
                                        Rounding::same(3.0),
                                        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 40)),
                                    );
                                }
                                let seg_hit = seg_r.shrink2(Vec2::new(6.0, 0.0));
                                if seg_hit.width() > 4.0 {
                                    let resp = ui.interact(seg_hit, Id::new(("medal_vid_seg", (ss * 100.0) as i32)), Sense::click_and_drag());
                                    if resp.dragged() {
                                        if let Some(pos) = resp.interact_pointer_pos() {
                                            let t = (((pos.x - inner_left) / inner_w).clamp(0.0, 1.0)) * dur;
                                            let clamped = t.clamp(state.trim_start_secs, state.trim_end_secs);
                                            state.player_pos_secs = clamped;
                                            ctx.data_mut(|d| d.insert_temp(scrub_id, true));
                                            if let Some(dec) = &state.decoder {
                                                dec.seek(clamped);
                                            }
                                        }
                                    } else if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                        state.edit_selected_vid_seg = if is_sel { None } else { Some((ss, se)) };
                                        state.edit_selected_aud_seg = None;
                                    }
                                }
                            }

                            for (is_start, hx_t) in [(true, state.trim_start_secs), (false, state.trim_end_secs)] {
                                let hx = (inner_left + ((hx_t / dur).clamp(0.0, 1.0)) * inner_w)
                                    .clamp(inner_left, inner_right);
                                let h_rect = Rect::from_center_size(Pos2::new(hx, tl_rect.center().y), Vec2::new(handle_w, tl_rect.height()));
                                let h_resp = ui.interact(h_rect.expand(4.0), Id::new(("medal_ed_trim_h", is_start)), Sense::drag());
                                if h_resp.dragged() {
                                    if let Some(pos) = h_resp.interact_pointer_pos() {
                                        let px_per_sec = inner_w / dur.max(0.001);
                                        let t_raw = (((pos.x - inner_left) / inner_w).clamp(0.0, 1.0)) * dur;
                                        let t_val = snap_secs_to_playhead(t_raw, state.player_pos_secs.clamp(0.0, dur), px_per_sec);
                                        if is_start {
                                            state.trim_start_secs = t_val.min((state.trim_end_secs - 0.2).max(0.0));
                                            if state.player_pos_secs < state.trim_start_secs {
                                                state.player_pos_secs = state.trim_start_secs;
                                            }
                                        } else {
                                            state.trim_end_secs = t_val.max((state.trim_start_secs + 0.2).min(dur));
                                            if state.player_pos_secs > state.trim_end_secs {
                                                state.player_pos_secs = state.trim_end_secs;
                                            }
                                        }
                                        let scrub_t = if is_start { state.trim_start_secs } else { state.trim_end_secs };
                                        ctx.data_mut(|d| d.insert_temp(scrub_id, true));
                                        if let Some(dec) = &state.decoder {
                                            dec.seek(scrub_t.max(0.0));
                                        }
                                    }
                                }
                                let _ = h_resp.on_hover_cursor(CursorIcon::ResizeHorizontal);
                                ui.painter().rect_filled(h_rect, Rounding::same(4.0), Color32::WHITE);
                            }

                            let start_x = inner_left + ((state.trim_start_secs / dur).clamp(0.0, 1.0)) * inner_w;
                            let end_x = inner_left + ((state.trim_end_secs / dur).clamp(0.0, 1.0)) * inner_w;
                            if start_x > tl_rect.left() {
                                ui.painter().rect_filled(Rect::from_min_max(tl_rect.left_top(), Pos2::new(start_x, tl_rect.bottom())), Rounding::ZERO, Color32::from_rgba_unmultiplied(0, 0, 0, 140));
                            }
                            if end_x < tl_rect.right() {
                                ui.painter().rect_filled(Rect::from_min_max(Pos2::new(end_x, tl_rect.top()), tl_rect.right_bottom()), Rounding::ZERO, Color32::from_rgba_unmultiplied(0, 0, 0, 140));
                            }
                            let ph_x = inner_left + ((smooth_pos / dur).clamp(0.0, 1.0)) * inner_w;
                            ui.painter().line_segment(
                                [Pos2::new(ph_x, tl_rect.top()), Pos2::new(ph_x, tl_rect.bottom())],
                                Stroke::new(1.8_f32, Color32::from_rgb(163, 230, 53)),
                            );

                            for tr in audio_tracks.iter().take(3) {
                                let aud_splits: Vec<f32> = state
                                    .edit_audio_split_points
                                    .iter()
                                    .filter(|&&(ti, _)| ti == tr.track_idx)
                                    .map(|&(_, t)| t)
                                    .collect();
                                let mut all_splits = state.edit_split_points.clone();
                                all_splits.extend(aud_splits);
                                let aud_segs = compute_timeline_segments(
                                    state.trim_start_secs,
                                    state.trim_end_secs,
                                    &state.edit_cut_ranges,
                                    &all_splits,
                                );
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let is_muted = state.edit_muted_tracks.contains(&tr.track_idx);
                                    let (lbl_r, lbl_resp) = ui.allocate_exact_size(Vec2::new(86.0, 20.0), Sense::click());
                                    ui.painter().rect_filled(
                                        lbl_r,
                                        Rounding::same(5.0),
                                        if is_muted { Color32::from_rgb(24, 24, 28) } else { Color32::from_rgb(30, 30, 35) },
                                    );
                                    let mic_r = Rect::from_center_size(Pos2::new(lbl_r.left() + 11.0, lbl_r.center().y), Vec2::splat(11.0));
                                    paint_icon(ui.painter(), mic_r, UiIcon::Speaker, if is_muted { text_dim() } else { text_primary() });
                                    ui.painter().text(
                                        Pos2::new(mic_r.right() + 5.0, lbl_r.center().y),
                                        egui::Align2::LEFT_CENTER,
                                        truncate_text(&tr.label, 9),
                                        FontId::proportional(10.5),
                                        if is_muted { text_dim() } else { text_primary() },
                                    );
                                    if lbl_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                        if is_muted {
                                            state.edit_muted_tracks.retain(|&i| i != tr.track_idx);
                                        } else {
                                            state.edit_muted_tracks.push(tr.track_idx);
                                        }
                                        edit_changed = true;
                                    }
                                    let (wf_r, _) = ui.allocate_exact_size(Vec2::new(track_w, 20.0), Sense::hover());
                                    ui.painter().rect_filled(wf_r, Rounding::same(5.0), Color32::from_rgb(20, 20, 24));
                                    let gap = if aud_segs.len() > 1 { 4.0_f32 } else { 0.0 };
                                    for (aseg_idx, &(ss, se)) in aud_segs.iter().enumerate() {
                                        let x0 = inner_left + ((ss / dur).clamp(0.0, 1.0)) * inner_w + if aseg_idx > 0 { gap * 0.5 } else { 0.0 };
                                        let x1 = inner_left + ((se / dur).clamp(0.0, 1.0)) * inner_w - if aseg_idx + 1 < aud_segs.len() { gap * 0.5 } else { 0.0 };
                                        if x1 <= x0 + 2.0 {
                                            continue;
                                        }
                                        let seg_r = Rect::from_min_max(Pos2::new(x0, wf_r.top() + 1.0), Pos2::new(x1, wf_r.bottom() - 1.0));
                                        let seg_muted = is_muted || state.edit_audio_mute_ranges.iter().any(|&(ti, ms, me)| {
                                            ti == tr.track_idx && ss >= ms - 0.05 && se <= me + 0.05
                                        });
                                        let is_sel = state
                                            .edit_selected_aud_seg
                                            .map(|(ti, a, b)| ti == tr.track_idx && (a - ss).abs() < 0.05 && (b - se).abs() < 0.05)
                                            .unwrap_or(false);
                                        ui.painter().rect_filled(
                                            seg_r,
                                            Rounding::same(4.0),
                                            if seg_muted { Color32::from_rgb(22, 22, 25) } else { Color32::from_rgb(28, 28, 33) },
                                        );
                                        let seg_w = seg_r.width();
                                        let nb = ((seg_w / 4.5).floor() as usize).clamp(4, 120);
                                        for bi in 0..nb {
                                            let bx = seg_r.left() + 3.0 + ((bi as f32 + 0.5) / nb as f32) * (seg_w - 6.0).max(1.0);
                                            let bt = ss + ((bi as f32 + 0.5) / nb as f32) * (se - ss);
                                            let pi = (((bt / dur).clamp(0.0, 0.999)) * tr.peaks.len() as f32) as usize;
                                            let amp = tr.peaks.get(pi).copied().unwrap_or(0.12);
                                            let hh = (amp * 7.5).max(1.5);
                                            let col = if seg_muted {
                                                Color32::from_rgba_unmultiplied(255, 255, 255, 28)
                                            } else {
                                                Color32::from_rgba_unmultiplied(163, 230, 53, 175)
                                            };
                                            ui.painter().line_segment(
                                                [Pos2::new(bx, seg_r.center().y - hh), Pos2::new(bx, seg_r.center().y + hh)],
                                                Stroke::new(1.6_f32, col),
                                            );
                                        }
                                        if is_sel {
                                            ui.painter().rect_stroke(
                                                seg_r,
                                                Rounding::same(4.0),
                                                Stroke::new(1.5_f32, Color32::from_rgb(163, 230, 53)),
                                            );
                                        }
                                        let resp = ui.interact(seg_r, Id::new(("medal_aud_seg", tr.track_idx, (ss * 100.0) as i32)), Sense::click());
                                        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                            state.edit_selected_aud_seg = if is_sel { None } else { Some((tr.track_idx, ss, se)) };
                                            state.edit_selected_vid_seg = None;
                                        }
                                    }
                                    let ap_x = inner_left + ((smooth_pos / dur).clamp(0.0, 1.0)) * inner_w;
                                    ui.painter().line_segment(
                                        [Pos2::new(ap_x, wf_r.top()), Pos2::new(ap_x, wf_r.bottom())],
                                        Stroke::new(1.4_f32, Color32::from_rgb(163, 230, 53)),
                                    );
                                });
                            }

                            if edit_changed {
                                if let Some(d) = &state.decoder {
                                    let track_cnt = audio_tracks.len();
                                    d.set_edit_state(
                                        state.effective_muted_tracks(track_cnt),
                                        state.edit_audio_mute_ranges.clone(),
                                        state.edit_cut_ranges.clone(),
                                    );
                                    d.set_track_volumes(state.active_stem_gains_vec(track_cnt));
                                }
                            }
                        });
                    }
                });

                let mut side_col_ui = ui.new_child(egui::UiBuilder::new().max_rect(anim_right_rect));
                side_col_ui.set_opacity(side_alpha);
                let r_head = Rect::from_min_size(anim_right_rect.left_top(), Vec2::new(anim_right_rect.width(), 50.0));
                side_col_ui.painter().line_segment(
                    [r_head.left_bottom(), r_head.right_bottom()],
                    Stroke::new(1.0_f32, Color32::from_rgb(34, 34, 38)),
                );
                side_col_ui.painter().text(
                    r_head.center(),
                    egui::Align2::CENTER_CENTER,
                    tr_ui("Details"),
                    ui_semibold(13.5),
                    Color32::WHITE,
                );
                side_col_ui.painter().line_segment(
                    [
                        Pos2::new(r_head.center().x - 28.0, r_head.bottom() - 1.0),
                        Pos2::new(r_head.center().x + 28.0, r_head.bottom() - 1.0),
                    ],
                    Stroke::new(2.0_f32, Color32::WHITE),
                );
                let fav_r = Rect::from_center_size(Pos2::new(r_head.right() - 54.0, r_head.center().y), Vec2::splat(28.0));
                let fav_resp = side_col_ui.interact(fav_r, Id::new("medal_player_fav"), Sense::click());
                if fav_resp.hovered() {
                    side_col_ui.painter().rect_filled(fav_r, Rounding::same(6.0), Color32::from_rgb(32, 32, 36));
                }
                paint_icon(
                    side_col_ui.painter(),
                    fav_r.shrink(7.0),
                    if clip.favorite { UiIcon::StarFilled } else { UiIcon::StarOutline },
                    if clip.favorite { STAR_GOLD } else if fav_resp.hovered() { Color32::WHITE } else { text_muted() },
                );
                if fav_resp.on_hover_text(tr_ui(if clip.favorite { "Favorited" } else { "Favorite" })).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    state.dispatch_ipc(IpcRequest::ToggleFavorite { id: clip.id }, now_secs);
                }
                let close_r = Rect::from_center_size(Pos2::new(r_head.right() - 22.0, r_head.center().y), Vec2::splat(28.0));
                let close_resp = side_col_ui.interact(close_r, Id::new("medal_player_close"), Sense::click());
                if close_resp.hovered() {
                    side_col_ui.painter().rect_filled(close_r, Rounding::same(6.0), Color32::from_rgb(32, 32, 36));
                }
                paint_icon(side_col_ui.painter(), close_r.shrink(8.0), UiIcon::Close, if close_resp.hovered() { Color32::WHITE } else { text_muted() });
                if close_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    should_close = true;
                }

                let r_body = Rect::from_min_max(
                    Pos2::new(anim_right_rect.left() + 20.0, r_head.bottom() + 20.0),
                    Pos2::new(anim_right_rect.right() - 20.0, anim_right_rect.bottom() - 68.0),
                );
                let mut side_ui = side_col_ui.new_child(egui::UiBuilder::new().max_rect(r_body));
                side_ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(RichText::new("CLIP TITLE").font(ui_semibold(10.5)).color(Color32::from_rgb(142, 142, 147)));
                    ui.add_space(6.0);
                    let base_title = clip.title.strip_suffix(" (Edited)").unwrap_or(&clip.title);
                    let is_auto_title = [
                        format!("{} Clip ", clip.game),
                        format!("{} Rec ", clip.game),
                        format!("{}_", clip.game),
                    ]
                    .iter()
                    .any(|pfx| {
                        base_title.strip_prefix(pfx.as_str()).is_some_and(|rest| {
                            !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit() || c == '_')
                        })
                    });
                    if is_auto_title {
                        let init_id = Id::new(("medal_title_init", clip.id, state.modal_opened_at.to_bits()));
                        let inited = ui.ctx().data(|d| d.get_temp::<bool>(init_id).unwrap_or(false));
                        if !inited {
                            state.rename_buf.clear();
                            ui.ctx().data_mut(|d| d.insert_temp(init_id, true));
                        }
                    }
                    let _ = egui::Frame::none()
                        .fill(Color32::from_rgb(24, 24, 27))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(44, 44, 50)))
                        .rounding(Rounding::same(6.0))
                        .inner_margin(Margin::symmetric(12.0, 9.0))
                        .show(ui, |ui| {
                            ui.set_width((r_body.width() - 24.0).max(120.0));
                            let mut edit = TextEdit::singleline(&mut state.rename_buf)
                                .desired_width(f32::INFINITY)
                                .frame(false)
                                .font(FontId::proportional(13.0));
                            if is_auto_title {
                                edit = edit.hint_text(
                                    RichText::new(&clip.title)
                                        .color(Color32::from_rgba_unmultiplied(235, 235, 240, 100)),
                                );
                            }
                            let resp = ui.add(edit);
                            if (resp.lost_focus() || ui.input(|i| i.key_pressed(Key::Enter)))
                                && !state.rename_buf.trim().is_empty()
                                && state.rename_buf.trim() != clip.title
                            {
                                state.dispatch_ipc(
                                    IpcRequest::RenameClip {
                                        id: clip.id,
                                        title: state.rename_buf.trim().to_owned(),
                                    },
                                    now_secs,
                                );
                            }
                        });

                    ui.add_space(18.0);
                    ui.label(RichText::new("GAME").font(ui_semibold(10.5)).color(Color32::from_rgb(142, 142, 147)));
                    ui.add_space(6.0);
                    let (game_box, _) = ui.allocate_exact_size(Vec2::new(r_body.width(), 38.0), Sense::hover());
                    ui.painter().rect_filled(game_box, Rounding::same(6.0), Color32::from_rgb(24, 24, 27));
                    ui.painter().rect_stroke(game_box, Rounding::same(6.0), Stroke::new(1.0_f32, Color32::from_rgb(44, 44, 50)));
                    let g_ic = Rect::from_center_size(Pos2::new(game_box.left() + 18.0, game_box.center().y), Vec2::splat(18.0));
                    paint_game_badge(ui, state, g_ic, &clip.game, ac);
                    ui.painter().text(
                        Pos2::new(g_ic.right() + 10.0, game_box.center().y),
                        egui::Align2::LEFT_CENTER,
                        truncate_text(&clip.game, 26),
                        FontId::proportional(13.0),
                        text_primary(),
                    );

                    ui.add_space(18.0);
                    ui.label(RichText::new("CREATED").font(ui_semibold(10.5)).color(Color32::from_rgb(142, 142, 147)));
                    ui.add_space(6.0);
                    let (cr_r, _) = ui.allocate_exact_size(Vec2::new(r_body.width(), 24.0), Sense::hover());
                    let cr_ic = Rect::from_center_size(Pos2::new(cr_r.left() + 8.0, cr_r.center().y), Vec2::splat(14.0));
                    paint_icon(ui.painter(), cr_ic, UiIcon::Scissors, Color32::from_rgb(163, 230, 53));
                    let res_fps = if clip.fps > 0 {
                        format!("{} {}fps", clip.resolution_badge(), clip.fps)
                    } else {
                        clip.resolution_badge()
                    };
                    ui.painter().text(
                        Pos2::new(cr_ic.right() + 8.0, cr_r.center().y),
                        egui::Align2::LEFT_CENTER,
                        format!("Clip  ({} • {res_fps})", clip.relative_time(now_unix)),
                        FontId::proportional(12.5),
                        text_primary(),
                    );

                    ui.add_space(18.0);
                    ui.label(RichText::new("FILE LOCATION").font(ui_semibold(10.5)).color(Color32::from_rgb(142, 142, 147)));
                    ui.add_space(6.0);
                    let (loc_r, loc_resp) = ui.allocate_exact_size(Vec2::new(r_body.width(), 34.0), Sense::click());
                    if loc_resp.hovered() {
                        ui.painter().rect_filled(loc_r, Rounding::same(6.0), Color32::from_rgb(28, 28, 32));
                    }
                    let dev_ic = Rect::from_center_size(Pos2::new(loc_r.left() + 10.0, loc_r.center().y), Vec2::splat(14.0));
                    paint_icon(ui.painter(), dev_ic, UiIcon::Monitor, text_primary());
                    let loc_txt = format!("On Device  ({} | {})", format_file_size(clip.size_bytes), clip.duration_str());
                    ui.painter().text(
                        Pos2::new(dev_ic.right() + 8.0, loc_r.center().y),
                        egui::Align2::LEFT_CENTER,
                        loc_txt,
                        FontId::proportional(12.5),
                        text_primary(),
                    );
                    let chev_r = Rect::from_center_size(Pos2::new(loc_r.right() - 10.0, loc_r.center().y), Vec2::splat(11.0));
                    paint_icon(ui.painter(), chev_r, UiIcon::ChevronRight, text_muted());
                    if loc_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        reveal_clip_with_toast(state, &clip.file_path, now_secs);
                    }
                });

                let r_foot = Rect::from_min_max(
                    Pos2::new(anim_right_rect.left(), anim_right_rect.bottom() - 64.0),
                    anim_right_rect.right_bottom(),
                );
                side_col_ui.painter().line_segment(
                    [r_foot.left_top(), r_foot.right_top()],
                    Stroke::new(1.0_f32, Color32::from_rgb(34, 34, 38)),
                );
                let foot_inner = r_foot.shrink2(Vec2::new(16.0, 15.0));
                let enc_busy = state.export_progress.is_some();
                let compress_w = if enc_busy { 146.0_f32 } else { 120.0_f32 };
                let side_w = ((foot_inner.width() - compress_w - 16.0) * 0.5).floor().max(64.0);
                let mut foot_ui = side_col_ui.new_child(egui::UiBuilder::new().max_rect(foot_inner));
                foot_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let del_col = Color32::from_rgb(244, 63, 94);
                    if hold_confirm_pill(
                        ui,
                        Id::new(("modal_del_hold", clip.id)),
                        Some(UiIcon::Trash),
                        rewind::i18n::tr(state.snapshot.config.language, "Delete"),
                        del_col,
                        Color32::from_rgba_unmultiplied(239, 68, 68, 22),
                        Some(side_w),
                    ) {
                        deleted_in_modal = true;
                    }
                    let trim = if state.trim_start_secs > 0.05 || (dur - state.trim_end_secs) > 0.05 {
                        Some((state.trim_start_secs, state.trim_end_secs))
                    } else {
                        None
                    };
                    export_split_pill(ui, state, &clip, trim, !enc_busy, now_secs);
                    if modal_action_pill_sized(
                        ui,
                        UiIcon::Library,
                        "Copy",
                        text_primary(),
                        Color32::from_rgb(28, 28, 32),
                        Color32::from_rgb(46, 46, 52),
                        text_primary(),
                        true,
                        None,
                        Some(side_w),
                    ) {
                        if copy_file_to_clipboard(&clip.file_path) {
                            state.status_banner = Some(("Copied video file to clipboard".to_owned(), now_secs));
                        }
                    }
                });

                let below_hit_rect = below_ui.min_rect();
                let can_backdrop_close = (now_secs - state.modal_opened_at) > 0.20
                    && !state.edit_discard_prompt_open
                    && state.active_popup == ActivePopup::None;
                let clicked_outside = can_backdrop_close
                    && bg_resp.clicked()
                    && bg_resp.interact_pointer_pos().is_some_and(|p| {
                        left_rect.contains(p)
                            && !video_box.contains(p)
                            && !below_hit_rect.contains(p)
                            && !m_prev_r.contains(p)
                            && !m_next_r.contains(p)
                    });
                if clicked_outside {
                    should_close = true;
                }
            });

        if deleted_in_modal {
            delete_clip_from_modal(ctx, state, clip.id, next_clip_id, prev_clip_id, now_secs);
            return;
        }
        if should_close {
            if has_unsaved_edits {
                state.edit_discard_prompt_open = true;
            } else {
                state.close_clip_modal();
                return;
            }
        }
    } else {
    let overlay_rect = Rect::from_min_max(
        Pos2::new(screen.left() + 58.0, screen.top() + 48.0),
        screen.right_bottom(),
    );
    let prev_cx = ((overlay_rect.left() + modal_rect.left()) * 0.5)
        .max(overlay_rect.left() + 20.0);
    let next_cx = ((modal_rect.right() + overlay_rect.right()) * 0.5)
        .min(overlay_rect.right() - 20.0);
    let prev_rect = Rect::from_center_size(
        Pos2::new(prev_cx, modal_rect.center().y),
        Vec2::new(36.0, 52.0),
    )
    .intersect(overlay_rect);
    let next_rect = Rect::from_center_size(
        Pos2::new(next_cx, modal_rect.center().y),
        Vec2::new(36.0, 52.0),
    )
    .intersect(overlay_rect);

    let now_unix = rewind::win_ffi::unix_now_secs();
    let mut should_close = false;
    let mut deleted_in_modal = false;

    egui::Area::new(Id::new("clip_modal_overlay"))
        .order(Order::Foreground)
        .constrain(false)
        .fixed_pos(overlay_rect.left_top())
        .show(ctx, |ui| {
            ui.set_min_size(overlay_rect.size());
            ui.set_max_size(overlay_rect.size());
            ui.set_opacity(modal_t);
            if let Some(blur_tex) = &state.modal_blur_tex {
                let sw = screen.width().max(1.0);
                let sh = screen.height().max(1.0);
                let uv = Rect::from_min_max(
                    Pos2::new(
                        ((overlay_rect.left() - screen.left()) / sw).clamp(0.0, 1.0),
                        ((overlay_rect.top() - screen.top()) / sh).clamp(0.0, 1.0),
                    ),
                    Pos2::new(
                        ((overlay_rect.right() - screen.left()) / sw).clamp(0.0, 1.0),
                        ((overlay_rect.bottom() - screen.top()) / sh).clamp(0.0, 1.0),
                    ),
                );
                ui.painter().image(
                    blur_tex.id(),
                    overlay_rect,
                    uv,
                    Color32::from_rgba_unmultiplied(255, 255, 255, (255.0 * modal_t) as u8),
                );
                ui.painter().rect_filled(
                    overlay_rect,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(8, 8, 10, (156.0 * modal_t) as u8),
                );
            } else {
                ui.painter().rect_filled(
                    overlay_rect,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(8, 8, 10, (224.0 * modal_t) as u8),
                );
            }

            let modal_r = if is_medal_theme() { 10.0 } else { 12.0 };
            let modal_shadow = Shadow {
                offset: Vec2::new(0.0, 20.0),
                blur: 48.0,
                spread: 4.0,
                color: Color32::from_rgba_unmultiplied(0, 0, 0, 185),
            };
            ui.painter()
                .add(modal_shadow.as_shape(modal_rect, Rounding::same(modal_r)));
            ui.painter().rect_filled(
                modal_rect,
                Rounding::same(modal_r),
                card_bg(),
            );
            ui.painter().rect_stroke(
                modal_rect,
                Rounding::same(modal_r),
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 32)),
            );

            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(modal_rect), |ui| {
                ui.vertical(|ui| {
                    ui.set_width(modal_w);
                    ui.spacing_mut().item_spacing.y = 0.0;

                    let medal_header = is_medal_theme();
                    let header_r = Rect::from_min_size(
                        modal_rect.left_top(),
                        Vec2::new(modal_w, if medal_header { 66.0 } else { 50.0 }),
                    );
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(header_r.shrink2(Vec2::new(18.0, 10.0))), |ui| {
                        if medal_header {
                            render_medal_clip_modal_header(
                                ui,
                                state,
                                &clip,
                                now_unix,
                                now_secs,
                                ac,
                                &mut should_close,
                            );
                            return;
                        }
                        ui.horizontal_centered(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;

                            let game_lbl = format!("{}  •  {}", clip.game, clip.relative_time(now_unix));
                            let g_text_w = ui
                                .painter()
                                .layout_no_wrap(game_lbl.clone(), FontId::proportional(11.0), text_muted())
                                .size()
                                .x;
                            let g_w = (g_text_w + 34.0).clamp(72.0, 210.0);
                            let (g_rect, _) =
                                ui.allocate_exact_size(Vec2::new(g_w, 24.0), Sense::hover());
                            ui.painter().rect_filled(
                                g_rect,
                                Rounding::same(6.0),
                                pill_bg(),
                            );
                            ui.painter().rect_stroke(
                                g_rect,
                                Rounding::same(6.0),
                                Stroke::new(1.0_f32, border_col()),
                            );
                            let g_icon_r = Rect::from_min_size(
                                Pos2::new(g_rect.left() + 6.0, g_rect.center().y - 7.0),
                                Vec2::splat(14.0),
                            );
                            paint_game_badge(ui, state, g_icon_r, &clip.game, ac);
                            ui.painter().text(
                                Pos2::new(g_icon_r.right() + 6.0, g_rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                game_lbl,
                                FontId::proportional(11.0),
                                text_muted(),
                            );

                            if state.rename_editing {
                                let resp = ui.add(
                                    TextEdit::singleline(&mut state.rename_buf)
                                        .desired_width(270.0)
                                        .font(FontId::proportional(14.5)),
                                );
                                if state.editor_rename_just_opened {
                                    resp.request_focus();
                                    state.editor_rename_just_opened = false;
                                }
                                let enter = ui.input(|i| i.key_pressed(Key::Enter));
                                let esc = ui.input(|i| i.key_pressed(Key::Escape));
                                let save_fg = contrasting_fg(ac);
                                let save_clicked = modal_action_pill(
                                    ui,
                                    UiIcon::Check,
                                    "Save",
                                    save_fg,
                                    ac,
                                    ac,
                                    save_fg,
                                );
                                if esc {
                                    state.rename_editing = false;
                                } else if save_clicked || (enter && resp.lost_focus()) || enter {
                                    state.rename_editing = false;
                                    if !state.rename_buf.trim().is_empty() {
                                        let new_name = state.rename_buf.trim().to_owned();
                                        state.dispatch_ipc(
                                            IpcRequest::RenameClip {
                                                id: clip.id,
                                                title: new_name,
                                            },
                                            now_secs,
                                        );
                                    }
                                }
                            } else {
                                let disp_title = friendly_clip_title(&clip.title, &clip.game);
                                let galley = ui.painter().layout_no_wrap(
                                    disp_title,
                                    FontId::proportional(15.0),
                                    text_primary(),
                                );
                                let pad_x = 8.0;
                                let pen_w = 13.0;
                                let gap = 7.0;
                                let total_w =
                                    (galley.size().x + pad_x * 2.0 + gap + pen_w).min(460.0);
                                let (t_rect, title_resp) = ui.allocate_exact_size(
                                    Vec2::new(total_w, 28.0),
                                    Sense::click(),
                                );
                                let hov = title_resp.hovered();
                                if hov {
                                    ui.painter().rect_filled(
                                        t_rect,
                                        Rounding::same(6.0),
                                        pill_bg(),
                                    );
                                }
                                ui.painter().galley(
                                    Pos2::new(
                                        t_rect.left() + pad_x,
                                        t_rect.center().y - galley.size().y * 0.5,
                                    ),
                                    galley,
                                    text_primary(),
                                );
                                let pen_rect = Rect::from_center_size(
                                    Pos2::new(t_rect.right() - pad_x - pen_w * 0.5, t_rect.center().y),
                                    Vec2::splat(pen_w),
                                );
                                paint_icon(
                                    ui.painter(),
                                    pen_rect,
                                    UiIcon::Edit,
                                    if hov { text_primary() } else { text_dim() },
                                );
                                if title_resp
                                    .on_hover_text(tr_ui("Click to rename"))
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    state.rename_buf = clip.title.clone();
                                    state.rename_editing = true;
                                    state.editor_rename_just_opened = true;
                                }
                            }

                            let (fr, fresp) =
                                ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                            ui.painter().rect_filled(
                                fr,
                                Rounding::same(8.0),
                                if fresp.hovered() {
                                    card_hover()
                                } else {
                                    pill_bg()
                                },
                            );
                            paint_icon(
                                ui.painter(),
                                fr.shrink(7.0),
                                UiIcon::Folder,
                                if fresp.hovered() {
                                    text_primary()
                                } else {
                                    text_muted()
                                },
                            );
                            if fresp
                                .on_hover_text(tr_ui("Show folder location"))
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                reveal_clip_with_toast(state, &clip.file_path, now_secs);
                            }

                            let res_fps = if clip.fps > 0 {
                                format!("{} {}fps", clip.resolution_badge(), clip.fps)
                            } else {
                                clip.resolution_badge()
                            };
                            ui.label(
                                RichText::new(format!(
                                    "•  {}  •  {}  •  {}",
                                    res_fps,
                                    format_file_size(clip.size_bytes),
                                    clip.relative_time(now_unix)
                                ))
                                .size(12.0)
                                .color(text_dim()),
                            );

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let (cr, cresp) =
                                    ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                                ui.painter().rect_filled(
                                    cr,
                                    Rounding::same(8.0),
                                    if cresp.hovered() {
                                        Color32::from_rgb(25, 27, 34)
                                    } else {
                                        Color32::TRANSPARENT
                                    },
                                );
                                paint_icon(ui.painter(), cr.shrink(8.0), UiIcon::Close, text_muted());
                                if cresp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    should_close = true;
                                }
                            });
                        });
                    });

                    let body_rect = Rect::from_min_max(
                        Pos2::new(modal_rect.left() + 14.0, header_r.bottom() + 8.0),
                        Pos2::new(modal_rect.right() - 14.0, modal_rect.bottom() - 20.0),
                    );
                    let content_w = body_rect.width().max(320.0);
                    let video_h = video_h_est;

                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(body_rect), |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(content_w);
                            ui.spacing_mut().item_spacing.y = 8.0;

                            let (video_rect, _) = ui.allocate_exact_size(
                                Vec2::new(content_w, video_h),
                                Sense::hover(),
                            );
                            let mut controls_bounds = video_rect;
                            let tex_sz_opt = state
                                .player_zero_copy
                                .as_ref()
                                .map(|z| [z.width as usize, z.height as usize])
                                .or_else(|| {
                                    state
                                        .player_nv12
                                        .as_ref()
                                        .map(|n| [n.width as usize, n.height as usize])
                                })
                                .or_else(|| {
                                    state
                                        .player_texture
                                        .as_ref()
                                        .or(modal_thumb.as_ref())
                                        .map(|t| t.size())
                                });
                            if let Some(sz) = tex_sz_opt {
                                let (fit_rect, want_nearest) = preview_fit_and_filter(
                                    video_rect,
                                    sz[0],
                                    sz[1],
                                    ppp,
                                    state.snapshot.config.stretch_clips_16_9,
                                );
                                if !state
                                    .player_zc_supported
                                    .load(std::sync::atomic::Ordering::Acquire)
                                {
                                    if let Some(dec) = &state.decoder {
                                        let eco_cap = if state.is_eco_active() { 1920 } else { 3840 };
                                        let tw = (((fit_rect.width() * ppp).ceil() as u32).div_ceil(64) * 64)
                                            .clamp(256, eco_cap);
                                        let th = (((fit_rect.height() * ppp).ceil() as u32).div_ceil(64) * 64)
                                            .clamp(144, eco_cap);
                                        if tw.abs_diff(state.player_last_target_dims.0) >= 64
                                            || th.abs_diff(state.player_last_target_dims.1) >= 64
                                        {
                                            state.player_last_target_dims = (tw, th);
                                            dec.set_target_dims(tw, th);
                                        }
                                    }
                                }
                                if let Some(ptex) = &mut state.player_texture {
                                    if want_nearest != state.player_texture_nearest {
                                        state.player_texture_nearest = want_nearest;
                                        if let Some(arc) = &state.last_player_frame {
                                            ptex.set(
                                                egui::ImageData::Color(arc.clone()),
                                                if want_nearest {
                                                    TextureOptions::NEAREST
                                                } else {
                                                    TextureOptions::LINEAR
                                                },
                                            );
                                        }
                                    }
                                }
                                let draw_rect = if modal_raw < 0.999 {
                                    if let Some(src) = ctx.data(|d| d.get_temp::<Rect>(Id::new("medal_modal_origin_rect"))) {
                                        Rect::from_min_max(
                                            Pos2::new(
                                                src.left() + (fit_rect.left() - src.left()) * modal_t,
                                                src.top() + (fit_rect.top() - src.top()) * modal_t,
                                            ),
                                            Pos2::new(
                                                src.right() + (fit_rect.right() - src.right()) * modal_t,
                                                src.bottom() + (fit_rect.bottom() - src.bottom()) * modal_t,
                                            ),
                                        )
                                    } else {
                                        let s = 0.94 + 0.06 * modal_t;
                                        Rect::from_center_size(fit_rect.center(), fit_rect.size() * s)
                                    }
                                } else {
                                    fit_rect
                                };
                                controls_bounds = draw_rect;
                                if state
                                    .player_zc_supported
                                    .load(std::sync::atomic::Ordering::Acquire)
                                    && state.player_zero_copy.is_some()
                                {
                                    let zc = state.player_zero_copy.clone().unwrap();
                                    let zc_flag = state.player_zc_supported.clone();
                                    let radius_px = 10.0_f32 * ppp;
                                    let cb = egui::PaintCallback {
                                        rect: draw_rect,
                                        callback: std::sync::Arc::new(
                                            eframe::egui_glow::CallbackFn::new(
                                                move |info, painter| {
                                                    if !crate::gl_interop::paint_dx11_frame(
                                                        painter.gl(),
                                                        &info,
                                                        &zc,
                                                        want_nearest,
                                                        radius_px,
                                                    ) {
                                                        zc_flag.store(
                                                            false,
                                                            std::sync::atomic::Ordering::Release,
                                                        );
                                                    }
                                                },
                                            ),
                                        ),
                                    };
                                    ui.painter().with_clip_rect(overlay_rect).add(cb);
                                    ui.painter().with_clip_rect(overlay_rect).rect_stroke(
                                        draw_rect,
                                        Rounding::same(10.0),
                                        Stroke::new(
                                            1.0_f32,
                                            Color32::from_rgba_unmultiplied(255, 255, 255, 22),
                                        ),
                                    );
                                } else if let Some(nv12) = state.player_nv12.clone() {
                                    let radius_px = 10.0_f32 * ppp;
                                    let cb = egui::PaintCallback {
                                        rect: draw_rect,
                                        callback: std::sync::Arc::new(
                                            eframe::egui_glow::CallbackFn::new(
                                                move |info, painter| {
                                                    crate::gl_interop::paint_nv12_frame(
                                                        painter.gl(),
                                                        &info,
                                                        &nv12,
                                                        want_nearest,
                                                        radius_px,
                                                    );
                                                },
                                            ),
                                        ),
                                    };
                                    ui.painter().with_clip_rect(overlay_rect).add(cb);
                                    ui.painter().with_clip_rect(overlay_rect).rect_stroke(
                                        draw_rect,
                                        Rounding::same(10.0),
                                        Stroke::new(
                                            1.0_f32,
                                            Color32::from_rgba_unmultiplied(255, 255, 255, 22),
                                        ),
                                    );
                                } else if let Some(tex) =
                                    state.player_texture.as_ref().or(modal_thumb.as_ref())
                                {
                                    paint_rounded_image(
                                        &ui.painter().with_clip_rect(overlay_rect),
                                        tex.id(),
                                        draw_rect,
                                        Rounding::same(10.0),
                                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                        Color32::WHITE,
                                    );
                                    ui.painter().with_clip_rect(overlay_rect).rect_stroke(
                                        draw_rect,
                                        Rounding::same(10.0),
                                        Stroke::new(
                                            1.0_f32,
                                            Color32::from_rgba_unmultiplied(255, 255, 255, 22),
                                        ),
                                    );
                                }
                            } else {
                                paint_empty_thumb_surface(
                                    ui.painter(),
                                    video_rect,
                                    Rounding::same(10.0),
                                );
                            }

                            if !preload_ready {
                                paint_preload_overlay(ui.painter(), controls_bounds, preload_pct, ac);
                            }

                            let mut overlay_ui =
                                ui.new_child(egui::UiBuilder::new().max_rect(controls_bounds));
                            render_player_controls_overlay(
                                &mut overlay_ui,
                                state,
                                controls_bounds,
                                controls_bounds,
                                dur,
                                ac,
                                hud_alpha,
                            );

                            let (panel_rect, _) = ui.allocate_exact_size(
                                Vec2::new(content_w, panel_h),
                                Sense::hover(),
                            );
                            if editor_t < 0.99 {
                            let qt_alpha = (1.0 - editor_t * 1.45).clamp(0.0, 1.0);
                            if qt_alpha > 0.01 {
                            let mut qt_ui = ui.new_child(egui::UiBuilder::new().max_rect(panel_rect));
                            qt_ui.set_clip_rect(panel_rect);
                            qt_ui.multiply_opacity(qt_alpha);
                            egui::Frame::none()
                                .inner_margin(Margin::ZERO)
                                .show(&mut qt_ui, |ui| {
                                    ui.set_width(content_w);
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 4.0;

                                        ui.horizontal(|ui| {
                                            if is_medal_theme() {
                                                let (sc_r, _) = ui.allocate_exact_size(
                                                    Vec2::splat(15.0),
                                                    Sense::hover(),
                                                );
                                                paint_icon(ui.painter(), sc_r, UiIcon::Scissors, ac);
                                                ui.label(
                                                    RichText::new(format!(
                                                        "Trim  •  {} - {}",
                                                        format_m_ss(state.trim_start_secs),
                                                        format_m_ss(state.trim_end_secs)
                                                    ))
                                                        .size(12.5)
                                                        .strong()
                                                        .color(text_primary()),
                                                );
                                            } else {
                                            let (sc_r, _) = ui.allocate_exact_size(
                                                Vec2::splat(16.0),
                                                Sense::hover(),
                                            );
                                            paint_icon(ui.painter(), sc_r, UiIcon::Scissors, ac);
                                            ui.label(
                                                RichText::new(tr_ui("Quick Trim"))
                                                    .size(13.0)
                                                    .strong()
                                                    .color(text_primary()),
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "•  {} - {}",
                                                    format_m_ss(state.trim_start_secs),
                                                    format_m_ss(state.trim_end_secs)
                                                ))
                                                    .size(12.0)
                                                    .color(text_muted()),
                                            );
                                            }

                                            if is_medal_theme() {
                                                ui.with_layout(
                                                    Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        ui.label(
                                                            RichText::new(tr_ui(
                                                                "Drag the ends to trim",
                                                            ))
                                                                .size(11.5)
                                                                .color(text_dim()),
                                                        );
                                                    },
                                                );
                                            } else {
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    let span_s = (state.trim_end_secs
                                                        - state.trim_start_secs)
                                                        .max(0.1);
                                                    let span_lbl = format!("{span_s:.1}s");
                                                    let bw =
                                                        (span_lbl.len() as f32 * 6.8 + 16.0)
                                                            .max(46.0);
                                                    let (db_r, _) = ui.allocate_exact_size(
                                                        Vec2::new(bw, 22.0),
                                                        Sense::hover(),
                                                    );
                                                    ui.painter().rect_filled(
                                                        db_r,
                                                        Rounding::same(8.0),
                                                        Color32::from_rgb(28, 28, 32),
                                                    );
                                                    ui.painter().text(
                                                        db_r.center(),
                                                        egui::Align2::CENTER_CENTER,
                                                        span_lbl,
                                                        FontId::monospace(11.0),
                                                        text_primary(),
                                                    );
                                                    ui.add_space(6.0);
                                                    let est_sz = ((clip.size_bytes as f32)
                                                        * (span_s / dur).clamp(0.0, 1.0))
                                                    .round()
                                                        as u64;
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "~{}",
                                                            format_file_size(est_sz)
                                                        ))
                                                        .size(11.0)
                                                        .color(text_dim()),
                                                    );
                                                },
                                            );
                                            }
                                        });

                                        let tl_w = ui.available_width().max(200.0);
                                        let tl_h = if is_medal_theme() { 56.0 } else { 28.0 };
                                        let (tl_rect, tl_resp) = ui.allocate_exact_size(
                                            Vec2::new(tl_w, tl_h),
                                            Sense::click_and_drag(),
                                        );
                                        if is_medal_theme() {
                                            let need_load = state.filmstrip_clip != Some(clip.id)
                                                || state.filmstrip_path.as_deref()
                                                    != Some(clip.file_path.as_str());
                                            if need_load {
                                                state.filmstrip_clip = Some(clip.id);
                                                state.filmstrip_path = Some(clip.file_path.clone());
                                                state.filmstrip_tex.clear();
                                                let (tx, rx) = std::sync::mpsc::channel();
                                                state.filmstrip_rx = Some(rx);
                                                let strip_path = clip.file_path.clone();
                                                let strip_dur = dur;
                                                std::thread::spawn(move || {
                                                    rewind::player::extract_filmstrip_stream(
                                                        std::path::Path::new(&strip_path),
                                                        strip_dur,
                                                        12,
                                                        112,
                                                        |w, h, rgba| tx.send((w, h, rgba)).is_ok(),
                                                    );
                                                });
                                            }
                                            if let Some(rx) = &state.filmstrip_rx {
                                                let mut disconnected = false;
                                                loop {
                                                    match rx.try_recv() {
                                                        Ok((w, h, rgba)) => {
                                                            let fi = state.filmstrip_tex.len();
                                                            let img = egui::ColorImage::from_rgba_unmultiplied(
                                                                [w as usize, h as usize],
                                                                &rgba,
                                                            );
                                                            let tex = ui.ctx().load_texture(
                                                                format!("filmstrip_{}_{}", clip.id, fi),
                                                                img,
                                                                egui::TextureOptions::LINEAR,
                                                            );
                                                            state.filmstrip_tex.push(tex);
                                                        }
                                                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                                                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                                            disconnected = true;
                                                            break;
                                                        }
                                                    }
                                                }
                                                if disconnected {
                                                    state.filmstrip_rx = None;
                                                } else {
                                                    ui.ctx().request_repaint_after(
                                                        std::time::Duration::from_millis(16),
                                                    );
                                                }
                                            }
                                        }
                                        let handle_w = 12.0_f32;
                                        let inner_left = tl_rect.left() + handle_w * 0.5;
                                        let inner_right = tl_rect.right() - handle_w * 0.5;
                                        let inner_w = (inner_right - inner_left).max(1.0);

                                        let mut start_x = inner_left
                                            + ((state.trim_start_secs / dur).clamp(0.0, 1.0))
                                                * inner_w;
                                        let mut end_x = inner_left
                                            + ((state.trim_end_secs / dur).clamp(0.0, 1.0))
                                                * inner_w;

                                        let drag_id = Id::new("trim_tl_drag_mode");
                                        if tl_resp.drag_started() {
                                            let mut mode = 3_u8;
                                            if let Some(pos) = tl_resp.interact_pointer_pos() {
                                                let d_s = (pos.x - start_x).abs();
                                                let d_e = (pos.x - end_x).abs();
                                                if d_s <= 16.0 && d_s <= d_e {
                                                    mode = 1;
                                                } else if d_e <= 16.0 {
                                                    mode = 2;
                                                }
                                            }
                                            ctx.data_mut(|d| d.insert_temp(drag_id, mode));
                                        }
                                        if tl_resp.drag_stopped() {
                                            ctx.data_mut(|d| d.insert_temp(drag_id, 0_u8));
                                        }
                                        if tl_resp.dragged() || tl_resp.clicked() {
                                            let mode = if tl_resp.dragged() {
                                                ctx.data_mut(|d| {
                                                    d.get_temp::<u8>(drag_id).unwrap_or(3)
                                                })
                                            } else if let Some(pos) = tl_resp.interact_pointer_pos()
                                            {
                                                let d_s = (pos.x - start_x).abs();
                                                let d_e = (pos.x - end_x).abs();
                                                if d_s <= 16.0 && d_s <= d_e {
                                                    1
                                                } else if d_e <= 16.0 {
                                                    2
                                                } else {
                                                    3
                                                }
                                            } else {
                                                3
                                            };

                                            if let Some(pos) = tl_resp.interact_pointer_pos() {
                                                let frac = ((pos.x - inner_left) / inner_w)
                                                    .clamp(0.0, 1.0);
                                                let t_val = frac * dur;
                                                match mode {
                                                    1 => {
                                                        let px_per_sec = inner_w / dur.max(0.001);
                                                        let t_snap = snap_secs_to_playhead(
                                                            t_val,
                                                            state.player_pos_secs.clamp(0.0, dur),
                                                            px_per_sec,
                                                        );
                                                        state.trim_start_secs = t_snap
                                                            .min((state.trim_end_secs - 0.2).max(0.0));
                                                        let scrub_t = state.trim_start_secs;
                                                        state.player_pos_secs = scrub_t;
                                                        ctx.data_mut(|d| d.insert_temp(scrub_id, true));
                                                        if let Some(dec) = &state.decoder {
                                                            let seek_id = Id::new("trim_scrub_seek");
                                                            let last = ctx.data(|d| d.get_temp::<(f64, f32)>(seek_id));
                                                            let send = match last {
                                                                Some((ts, tv)) => now_secs - ts >= 0.05 || (tv - scrub_t).abs() >= 0.02,
                                                                None => true,
                                                            };
                                                            if send {
                                                                ctx.data_mut(|d| d.insert_temp(seek_id, (now_secs, scrub_t)));
                                                                dec.seek(scrub_t.max(0.0));
                                                                ctx.request_repaint_after(std::time::Duration::from_millis(16));
                                                            }
                                                        }
                                                    }
                                                    2 => {
                                                        let px_per_sec = inner_w / dur.max(0.001);
                                                        let t_snap = snap_secs_to_playhead(
                                                            t_val,
                                                            state.player_pos_secs.clamp(0.0, dur),
                                                            px_per_sec,
                                                        );
                                                        state.trim_end_secs = t_snap
                                                            .max((state.trim_start_secs + 0.2).min(dur));
                                                        let scrub_t = state.trim_end_secs;
                                                        state.player_pos_secs = scrub_t;
                                                        ctx.data_mut(|d| d.insert_temp(scrub_id, true));
                                                        if let Some(dec) = &state.decoder {
                                                            let seek_id = Id::new("trim_scrub_seek");
                                                            let last = ctx.data(|d| d.get_temp::<(f64, f32)>(seek_id));
                                                            let send = match last {
                                                                Some((ts, tv)) => now_secs - ts >= 0.05 || (tv - scrub_t).abs() >= 0.02,
                                                                None => true,
                                                            };
                                                            if send {
                                                                ctx.data_mut(|d| d.insert_temp(seek_id, (now_secs, scrub_t)));
                                                                dec.seek(scrub_t.max(0.0));
                                                                ctx.request_repaint_after(std::time::Duration::from_millis(16));
                                                            }
                                                        }
                                                    }
                                                    _ => {
                                                        let clamped = t_val.clamp(
                                                            state.trim_start_secs,
                                                            state.trim_end_secs,
                                                        );
                                                        state.player_pos_secs = clamped;
                                                        if let Some(dec) = &state.decoder {
                                                            dec.seek(clamped);
                                                        }
                                                    }
                                                }
                                            }
                                            start_x = inner_left
                                                + ((state.trim_start_secs / dur).clamp(0.0, 1.0))
                                                    * inner_w;
                                            end_x = inner_left
                                                + ((state.trim_end_secs / dur).clamp(0.0, 1.0))
                                                    * inner_w;
                                        }
                                        let active_trim_mode = if tl_resp.dragged() {
                                            ctx.data(|d| d.get_temp::<u8>(drag_id).unwrap_or(0))
                                        } else {
                                            0
                                        };
                                        paint_timecode_pill(
                                            ctx,
                                            Id::new(("trim_tip_s", clip.id)),
                                            Pos2::new(start_x, tl_rect.top() - 4.0),
                                            state.trim_start_secs,
                                            active_trim_mode == 1,
                                        );
                                        paint_timecode_pill(
                                            ctx,
                                            Id::new(("trim_tip_e", clip.id)),
                                            Pos2::new(end_x, tl_rect.top() - 4.0),
                                            state.trim_end_secs,
                                            active_trim_mode == 2,
                                        );

                                        let medal_tl = is_medal_theme();
                                        ui.painter().rect_filled(
                                            tl_rect,
                                            Rounding::same(8.0),
                                            if medal_tl {
                                                Color32::from_rgb(20, 20, 23)
                                            } else {
                                                Color32::from_rgb(24, 24, 27)
                                            },
                                        );
                                        let has_strip = medal_tl && !state.filmstrip_tex.is_empty();
                                        if has_strip {
                                            let painter = ui.painter().with_clip_rect(tl_rect);
                                            let n = state.filmstrip_tex.len();
                                            let tile_h = tl_rect.height();
                                            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                                            let mut x = tl_rect.left();
                                            let mut idx = 0;
                                            while x < tl_rect.right() - 0.5 {
                                                let tex = &state.filmstrip_tex[idx.min(n - 1)];
                                                let sz = tex.size();
                                                let aspect = if sz[1] > 0 {
                                                    sz[0] as f32 / sz[1] as f32
                                                } else {
                                                    16.0 / 9.0
                                                };
                                                let tile_w = (tile_h * aspect).max(24.0);
                                                let tile_rect = Rect::from_min_size(
                                                    Pos2::new(x, tl_rect.top()),
                                                    Vec2::new(tile_w + 0.5, tile_h),
                                                );
                                                painter.image(tex.id(), tile_rect, uv, Color32::WHITE);
                                                x += tile_w;
                                                idx += 1;
                                            }
                                            if start_x > tl_rect.left() {
                                                ui.painter().rect_filled(
                                                    Rect::from_min_max(
                                                        tl_rect.left_top(),
                                                        Pos2::new(start_x, tl_rect.bottom()),
                                                    ),
                                                    Rounding::ZERO,
                                                    Color32::from_rgba_unmultiplied(0, 0, 0, 120),
                                                );
                                            }
                                            if end_x < tl_rect.right() {
                                                ui.painter().rect_filled(
                                                    Rect::from_min_max(
                                                        Pos2::new(end_x, tl_rect.top()),
                                                        tl_rect.right_bottom(),
                                                    ),
                                                    Rounding::ZERO,
                                                    Color32::from_rgba_unmultiplied(0, 0, 0, 120),
                                                );
                                            }
                                            ui.painter().rect_stroke(
                                                tl_rect,
                                                Rounding::same(8.0),
                                                Stroke::new(1.0_f32, Color32::from_rgb(56, 56, 62)),
                                            );
                                        } else if medal_tl {
                                            ui.painter().rect_stroke(
                                                tl_rect,
                                                Rounding::same(8.0),
                                                Stroke::new(1.0_f32, Color32::from_rgb(42, 42, 48)),
                                            );
                                        }

                                        let sel_rect = Rect::from_min_max(
                                            Pos2::new(start_x, tl_rect.top() + 1.0),
                                            Pos2::new(end_x, tl_rect.bottom() - 1.0),
                                        );
                                        if !has_strip {
                                            ui.painter().rect_filled(
                                                sel_rect,
                                                Rounding::ZERO,
                                                if medal_tl {
                                                    Color32::from_rgba_unmultiplied(255, 255, 255, 16)
                                                } else {
                                                    Color32::from_rgba_unmultiplied(
                                                        ac.r(),
                                                        ac.g(),
                                                        ac.b(),
                                                        16,
                                                    )
                                                },
                                            );
                                        }
                                        if !medal_tl {
                                            ui.painter().line_segment(
                                                [sel_rect.left_top(), sel_rect.right_top()],
                                                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(ac.r(), ac.g(), ac.b(), 140)),
                                            );
                                            ui.painter().line_segment(
                                                [sel_rect.left_bottom(), sel_rect.right_bottom()],
                                                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(ac.r(), ac.g(), ac.b(), 140)),
                                            );
                                        }

                                        let bar_count = if has_strip {
                                            0
                                        } else {
                                            ((inner_w / 5.5).floor() as usize).clamp(32, 140)
                                        };
                                        let main_peaks = audio_tracks.first().map(|t| t.peaks.as_slice());
                                        for b_idx in 0..bar_count {
                                            let bx = inner_left
                                                + ((b_idx as f32 + 0.5) / bar_count as f32)
                                                    * inner_w;
                                            let amp = if let Some(pks) = main_peaks {
                                                let pi = (b_idx * pks.len()) / bar_count;
                                                pks.get(pi).copied().unwrap_or(0.25)
                                            } else {
                                                let seed = ((clip.id as u64)
                                                    .wrapping_mul(6364136223846793005)
                                                    ^ (b_idx as u64)
                                                        .wrapping_mul(1442695040888963407))
                                                .rotate_left(13);
                                                0.25 + ((seed % 100) as f32 / 100.0) * 0.70
                                            };
                                            let half_h = (amp * if medal_tl { 15.0 } else { 10.0 }).max(2.5);
                                            let bar_t = ((b_idx as f32 + 0.5) / bar_count as f32) * dur;
                                            let in_cut = state
                                                .edit_cut_ranges
                                                .iter()
                                                .any(|&(cs, ce)| bar_t >= cs && bar_t <= ce);
                                            let in_range = bx >= start_x && bx <= end_x;
                                            let bar_col = if in_cut {
                                                Color32::from_rgba_unmultiplied(255, 255, 255, 18)
                                            } else if in_range {
                                                if medal_tl {
                                                    Color32::from_rgba_unmultiplied(226, 226, 232, 235)
                                                } else {
                                                    Color32::from_rgba_unmultiplied(
                                                        ac.r(),
                                                        ac.g(),
                                                        ac.b(),
                                                        220,
                                                    )
                                                }
                                            } else if medal_tl {
                                                Color32::from_rgba_unmultiplied(255, 255, 255, 70)
                                            } else {
                                                Color32::from_rgba_unmultiplied(255, 255, 255, 52)
                                            };
                                            ui.painter().line_segment(
                                                [
                                                    Pos2::new(bx, tl_rect.center().y - half_h),
                                                    Pos2::new(bx, tl_rect.center().y + half_h),
                                                ],
                                                Stroke::new(2.0_f32, bar_col),
                                            );
                                        }

                                        for &(cs, ce) in &state.edit_cut_ranges {
                                            let cx0 = inner_left + ((cs / dur).clamp(0.0, 1.0)) * inner_w;
                                            let cx1 = inner_left + ((ce / dur).clamp(0.0, 1.0)) * inner_w;
                                            if cx1 > cx0 {
                                                ui.painter().rect_filled(
                                                    Rect::from_min_max(
                                                        Pos2::new(cx0, tl_rect.top() + 2.0),
                                                        Pos2::new(cx1, tl_rect.bottom() - 2.0),
                                                    ),
                                                    Rounding::ZERO,
                                                    Color32::from_rgb(17, 18, 22),
                                                );
                                            }
                                        }

                                        let playhead_x = inner_left
                                            + ((smooth_pos / dur).clamp(0.0, 1.0))
                                                * inner_w;
                                        let ph_col = if medal_tl { Color32::WHITE } else { ac };
                                        ui.painter().line_segment(
                                            [
                                                Pos2::new(playhead_x, tl_rect.top() + 2.0),
                                                Pos2::new(playhead_x, tl_rect.bottom() - 2.0),
                                            ],
                                            Stroke::new(1.6_f32, ph_col),
                                        );
                                        ui.painter().circle_filled(
                                            Pos2::new(playhead_x, tl_rect.top() + 2.0),
                                            3.5,
                                            ph_col,
                                        );

                                        let grip_col = if medal_tl {
                                            Color32::from_rgb(20, 20, 23)
                                        } else {
                                            Color32::from_rgb(40, 46, 58)
                                        };
                                        for hx in [start_x, end_x] {
                                            let h_rect = Rect::from_center_size(
                                                Pos2::new(hx, tl_rect.center().y),
                                                Vec2::new(handle_w, tl_h),
                                            );
                                            ui.painter().rect_filled(
                                                h_rect,
                                                Rounding::same(if medal_tl { 6.0 } else { 5.0 }),
                                                Color32::WHITE,
                                            );
                                            ui.painter().line_segment(
                                                [
                                                    Pos2::new(hx, h_rect.top() + if medal_tl { 12.0 } else { 8.0 }),
                                                    Pos2::new(hx, h_rect.bottom() - if medal_tl { 12.0 } else { 8.0 }),
                                                ],
                                                Stroke::new(1.6_f32, grip_col),
                                            );
                                        }
                                        let _ = tl_resp
                                            .on_hover_cursor(CursorIcon::ResizeHorizontal);
                                    });
                                });
                            }
                            }

                            if editor_t > 0.01 {
                                let ed_alpha = ((editor_t - 0.12) / 0.88).clamp(0.0, 1.0);
                                if ed_alpha > 0.01 {
                                let mut ed_ui = ui.new_child(egui::UiBuilder::new().max_rect(panel_rect));
                                ed_ui.set_clip_rect(panel_rect);
                                ed_ui.multiply_opacity(ed_alpha);
                                let ui = &mut ed_ui;
                                let mut edit_changed = false;
                                let vid_segs = compute_timeline_segments(
                                    state.trim_start_secs,
                                    state.trim_end_secs,
                                    &state.edit_cut_ranges,
                                    &state.edit_split_points,
                                );
                                egui::Frame::none()
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::NONE)
                                    .rounding(Rounding::same(8.0))
                                    .inner_margin(Margin::symmetric(2.0, 4.0))
                                    .show(ui, |ui| {
                                        ui.set_width((content_w - 4.0).max(200.0));
                                        ui.spacing_mut().item_spacing.y = 4.0;

                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            let ph = state.player_pos_secs.clamp(0.0, dur);
                                            let can_split = vid_segs
                                                .iter()
                                                .any(|&(s, e)| ph > s + 0.15 && ph < e - 0.15);
                                            if modal_action_pill_ex(
                                                ui,
                                                UiIcon::Scissors,
                                                "Split",
                                                if can_split { text_primary() } else { text_dim() },
                                                ed_neutral(Color32::from_rgb(31, 31, 34), Color32::from_rgb(28, 31, 39)),
                                                Color32::TRANSPARENT,
                                                if can_split { ac } else { text_dim() },
                                                can_split,
                                                Some("Split clip at playhead"),
                                            ) {
                                                if let Some((ti, _, _)) = state.edit_selected_aud_seg {
                                                    state.edit_audio_split_points.push((ti, ph));
                                                    state.edit_selected_aud_seg = None;
                                                } else {
                                                    state.edit_split_points.push(ph);
                                                    state.edit_selected_vid_seg = None;
                                                }
                                            }

                                            let can_del_vid = state.edit_selected_vid_seg.is_some()
                                                && vid_segs.len() > 1;
                                            if modal_action_pill_ex(
                                                ui,
                                                UiIcon::Trash,
                                                "Delete Segment",
                                                if can_del_vid { text_primary() } else { text_dim() },
                                                ed_neutral(Color32::from_rgb(31, 31, 34), Color32::from_rgb(28, 31, 39)),
                                                Color32::TRANSPARENT,
                                                if can_del_vid { Color32::from_rgb(244, 63, 94) } else { text_dim() },
                                                can_del_vid,
                                                Some("Click a split clip segment below, then Delete Segment"),
                                            ) {
                                                if let Some((ss, se)) = state.edit_selected_vid_seg.take() {
                                                    state.edit_cut_ranges.push((ss, se));
                                                    edit_changed = true;
                                                }
                                            }

                                            let seg_sel_muted = if let Some((ti, ss, se)) = state.edit_selected_aud_seg {
                                                state.edit_audio_mute_ranges.iter().any(|&(mt, ms, me)| {
                                                    mt == ti && ms.min(me) < se - 0.05 && ms.max(me) > ss + 0.05
                                                })
                                            } else if let Some((ss, se)) = state.edit_selected_vid_seg {
                                                !audio_tracks.is_empty()
                                                    && audio_tracks.iter().all(|tr| {
                                                        state.edit_audio_mute_ranges.iter().any(|&(mt, ms, me)| {
                                                            mt == tr.track_idx
                                                                && ms.min(me) < se - 0.05
                                                                && ms.max(me) > ss + 0.05
                                                        })
                                                    })
                                            } else {
                                                false
                                            };
                                            let can_mute_seg = state.edit_selected_aud_seg.is_some()
                                                || (state.edit_selected_vid_seg.is_some() && !audio_tracks.is_empty());
                                            if modal_action_pill_ex(
                                                ui,
                                                UiIcon::Speaker,
                                                if seg_sel_muted { "Unmute Segment" } else { "Mute Segment" },
                                                if can_mute_seg { text_primary() } else { text_dim() },
                                                ed_neutral(Color32::from_rgb(31, 31, 34), Color32::from_rgb(28, 31, 39)),
                                                Color32::TRANSPARENT,
                                                if can_mute_seg { ac } else { text_dim() },
                                                can_mute_seg,
                                                Some("Click a split clip or audio segment below, then Mute Segment"),
                                            ) {
                                                let unmute_range = |ranges: &mut Vec<(usize, f32, f32)>, target_ti: usize, ss: f32, se: f32| {
                                                    let mut next = Vec::with_capacity(ranges.len());
                                                    for (mt, ms, me) in ranges.drain(..) {
                                                        let lo = ms.min(me);
                                                        let hi = ms.max(me);
                                                        if mt != target_ti || hi <= ss + 0.05 || lo >= se - 0.05 {
                                                            next.push((mt, ms, me));
                                                        } else {
                                                            if lo + 0.05 < ss {
                                                                next.push((mt, lo, ss));
                                                            }
                                                            if hi > se + 0.05 {
                                                                next.push((mt, se, hi));
                                                            }
                                                        }
                                                    }
                                                    *ranges = next;
                                                };
                                                if let Some((ti, ss, se)) = state.edit_selected_aud_seg {
                                                    if seg_sel_muted {
                                                        unmute_range(&mut state.edit_audio_mute_ranges, ti, ss, se);
                                                    } else {
                                                        state.edit_audio_mute_ranges.push((ti, ss, se));
                                                    }
                                                    edit_changed = true;
                                                } else if let Some((ss, se)) = state.edit_selected_vid_seg {
                                                    if seg_sel_muted {
                                                        for tr in &audio_tracks {
                                                            unmute_range(&mut state.edit_audio_mute_ranges, tr.track_idx, ss, se);
                                                        }
                                                    } else {
                                                        for tr in &audio_tracks {
                                                            let exists = state.edit_audio_mute_ranges.iter().any(|&(mt, ms, me)| {
                                                                mt == tr.track_idx && ms.min(me) < se - 0.05 && ms.max(me) > ss + 0.05
                                                            });
                                                            if !exists {
                                                                state.edit_audio_mute_ranges.push((tr.track_idx, ss, se));
                                                            }
                                                        }
                                                    }
                                                    edit_changed = true;
                                                }
                                            }

                                            let has_any = !state.edit_split_points.is_empty()
                                                || !state.edit_cut_ranges.is_empty()
                                                || !state.edit_audio_split_points.is_empty()
                                                || !state.edit_audio_mute_ranges.is_empty()
                                                || !state.edit_muted_tracks.is_empty()
                                                || !state.edit_track_volumes.is_empty()
                                                || state.edit_solo_track.is_some();
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                let span_s = (state.trim_end_secs - state.trim_start_secs).max(0.1);
                                                ui.label(
                                                    RichText::new(format!(
                                                        "{} - {}  ({span_s:.1}s)",
                                                        format_m_ss(state.trim_start_secs),
                                                        format_m_ss(state.trim_end_secs)
                                                    ))
                                                    .size(11.0)
                                                    .color(text_muted()),
                                                );
                                                if has_any
                                                    && modal_action_pill_sized(
                                                        ui,
                                                        UiIcon::Close,
                                                        "Reset",
                                                        text_muted(),
                                                        pill_bg(),
                                                        border_col(),
                                                        text_muted(),
                                                        true,
                                                        None,
                                                        None,
                                                    )
                                                {
                                                    state.edit_split_points.clear();
                                                    state.edit_cut_ranges.clear();
                                                    state.edit_audio_split_points.clear();
                                                    state.edit_audio_mute_ranges.clear();
                                                    state.edit_muted_tracks.clear();
                                                    state.edit_track_volumes.clear();
                                                    state.edit_solo_track = None;
                                                    state.edit_selected_vid_seg = None;
                                                    state.edit_selected_aud_seg = None;
                                                    edit_changed = true;
                                                }
                                            });
                                        });

                                        let track_area = ui.available_rect_before_wrap();
                                        let shared_track_left = track_area.left() + 210.0;
                                        let shared_track_w = (track_area.right() - shared_track_left).max(80.0);

                                        let (ruler_row_r, _) = ui.allocate_exact_size(
                                            Vec2::new(track_area.width(), 18.0),
                                            Sense::hover(),
                                        );
                                        let ruler_r = Rect::from_min_size(
                                            Pos2::new(shared_track_left, ruler_row_r.top()),
                                            Vec2::new(shared_track_w, 18.0),
                                        );
                                        let rw = shared_track_w;
                                        let ruler_resp = ui.interact(
                                            ruler_r,
                                            Id::new(("ed_ruler", clip.id)),
                                            Sense::click_and_drag(),
                                        );
                                        {
                                            let step_secs = if dur <= 15.0 {
                                                2.0_f32
                                            } else if dur <= 45.0 {
                                                5.0_f32
                                            } else {
                                                10.0_f32
                                            };
                                            let mut t_tick = 0.0_f32;
                                            while t_tick <= dur + 0.01 {
                                                let tx = ruler_r.left() + (t_tick / dur).clamp(0.0, 1.0) * rw;
                                                ui.painter().line_segment(
                                                    [Pos2::new(tx, ruler_r.bottom() - 5.0), Pos2::new(tx, ruler_r.bottom())],
                                                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 45)),
                                                );
                                                ui.painter().text(
                                                    Pos2::new(tx + 2.0, ruler_r.top() + 1.0),
                                                    egui::Align2::LEFT_TOP,
                                                    format_m_ss(t_tick),
                                                    FontId::monospace(9.5),
                                                    text_dim(),
                                                );
                                                t_tick += step_secs;
                                            }
                                            let ph_x = ruler_r.left() + (smooth_pos / dur).clamp(0.0, 1.0) * rw;
                                            ui.painter().circle_filled(Pos2::new(ph_x, ruler_r.bottom() - 2.0), 3.0, ac);
                                            if (ruler_resp.clicked() || ruler_resp.dragged()) && ruler_resp.interact_pointer_pos().is_some() {
                                                if let Some(pos) = ruler_resp.interact_pointer_pos() {
                                                    let t = (((pos.x - ruler_r.left()) / rw.max(1.0)).clamp(0.0, 1.0)) * dur;
                                                    state.player_pos_secs = t;
                                                    if let Some(d) = &state.decoder {
                                                        d.seek(t);
                                                    }
                                                }
                                            }
                                        }

                                        let (clip_row_r, _) = ui.allocate_exact_size(
                                            Vec2::new(track_area.width(), 26.0),
                                            Sense::hover(),
                                        );
                                        {
                                            let vl_r = Rect::from_min_size(clip_row_r.left_top(), Vec2::new(112.0, 26.0));
                                            ui.painter().rect_filled(vl_r, Rounding::same(6.0), ed_neutral(Color32::from_rgb(27, 27, 30), Color32::from_rgb(27, 30, 38)));
                                            let v_ic = Rect::from_center_size(Pos2::new(vl_r.left() + 13.0, vl_r.center().y), Vec2::splat(13.0));
                                            paint_icon(ui.painter(), v_ic, UiIcon::Scissors, ac);
                                            ui.painter().text(
                                                Pos2::new(vl_r.left() + 24.0, vl_r.center().y),
                                                egui::Align2::LEFT_CENTER,
                                                tr_ui("Clip"),
                                                FontId::proportional(11.0),
                                                text_primary(),
                                            );

                                            let vw = shared_track_w;
                                            let vt_r = Rect::from_min_size(
                                                Pos2::new(shared_track_left, clip_row_r.top()),
                                                Vec2::new(vw, 26.0),
                                            );
                                            ui.painter().rect_filled(vt_r, Rounding::same(6.0), Color32::from_rgb(16, 16, 19));
                                            let gap = if vid_segs.len() > 1 { 2.0_f32 } else { 0.0 };
                                            for &(ss, se) in &vid_segs {
                                                let x0 = vt_r.left() + ((ss / dur).clamp(0.0, 1.0)) * vw + gap * 0.5;
                                                let x1 = vt_r.left() + ((se / dur).clamp(0.0, 1.0)) * vw - gap * 0.5;
                                                if x1 <= x0 + 2.0 {
                                                    continue;
                                                }
                                                let seg_r = Rect::from_min_max(Pos2::new(x0, vt_r.top() + 1.0), Pos2::new(x1, vt_r.bottom() - 1.0));
                                                let is_sel = state
                                                    .edit_selected_vid_seg
                                                    .map(|(a, b)| (a - ss).abs() < 0.05 && (b - se).abs() < 0.05)
                                                    .unwrap_or(false);
                                                ui.painter().rect_filled(seg_r, Rounding::same(5.0), ed_neutral(Color32::from_rgb(36, 36, 40), Color32::from_rgb(28, 32, 42)));
                                                if is_sel {
                                                    ui.painter().rect_stroke(
                                                        seg_r,
                                                        Rounding::same(5.0),
                                                        Stroke::new(1.5_f32, ac),
                                                    );
                                                }
                                                if seg_r.width() > 48.0 {
                                                    ui.painter().text(
                                                        Pos2::new(seg_r.left() + 14.0, seg_r.center().y),
                                                        egui::Align2::LEFT_CENTER,
                                                        format!("{:.1}s", se - ss),
                                                        FontId::monospace(10.0),
                                                        if is_sel { text_primary() } else { text_muted() },
                                                    );
                                                }
                                                let resp = ui.interact(seg_r, Id::new(("vid_seg", (ss * 100.0) as i32)), Sense::click());
                                                if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                    state.edit_selected_vid_seg = if is_sel { None } else { Some((ss, se)) };
                                                    state.edit_selected_aud_seg = None;
                                                }
                                            }
                                            let ph_x = vt_r.left() + (smooth_pos / dur).clamp(0.0, 1.0) * vw;
                                            ui.painter().line_segment(
                                                [Pos2::new(ph_x, vt_r.top()), Pos2::new(ph_x, vt_r.bottom())],
                                                Stroke::new(1.4_f32, ac),
                                            );

                                            let handle_w = 10.0_f32;
                                            let grip_col = ed_neutral(
                                                Color32::from_rgb(44, 44, 48),
                                                Color32::from_rgb(40, 46, 58),
                                            );
                                            for (is_start, hx_t) in [(true, state.trim_start_secs), (false, state.trim_end_secs)] {
                                                let hx = (vt_r.left() + ((hx_t / dur).clamp(0.0, 1.0)) * vw)
                                                    .clamp(vt_r.left() + handle_w * 0.5, vt_r.right() - handle_w * 0.5);
                                                let h_rect = Rect::from_center_size(Pos2::new(hx, vt_r.center().y), Vec2::new(handle_w, 26.0));
                                                let h_resp = ui.interact(h_rect.expand(3.0), Id::new(("ed_trim_h", is_start)), Sense::drag());
                                                if h_resp.dragged() {
                                                    if let Some(pos) = h_resp.interact_pointer_pos() {
                                                        let px_per_sec = vw / dur.max(0.001);
                                                        let t_raw = (((pos.x - vt_r.left()) / vw.max(1.0)).clamp(0.0, 1.0)) * dur;
                                                        let t_val = snap_secs_to_playhead(t_raw, state.player_pos_secs.clamp(0.0, dur), px_per_sec);
                                                        if is_start {
                                                            state.trim_start_secs = t_val.min((state.trim_end_secs - 0.2).max(0.0));
                                                            if state.player_pos_secs < state.trim_start_secs {
                                                                state.player_pos_secs = state.trim_start_secs;
                                                            }
                                                        } else {
                                                            state.trim_end_secs = t_val.max((state.trim_start_secs + 0.2).min(dur));
                                                            if state.player_pos_secs > state.trim_end_secs {
                                                                state.player_pos_secs = state.trim_end_secs;
                                                            }
                                                        }
                                                        let scrub_t = if is_start { state.trim_start_secs } else { state.trim_end_secs };
                                                        ctx.data_mut(|d| d.insert_temp(scrub_id, true));
                                                        if let Some(dec) = &state.decoder {
                                                            let seek_id = Id::new("trim_scrub_seek");
                                                            let last = ctx.data(|d| d.get_temp::<(f64, f32)>(seek_id));
                                                            let send = match last {
                                                                Some((ts, tv)) => now_secs - ts >= 0.05 || (tv - scrub_t).abs() >= 0.02,
                                                                None => true,
                                                            };
                                                            if send {
                                                                ctx.data_mut(|d| d.insert_temp(seek_id, (now_secs, scrub_t)));
                                                                dec.seek(scrub_t.max(0.0));
                                                                ctx.request_repaint_after(std::time::Duration::from_millis(16));
                                                            }
                                                        }
                                                    }
                                                }
                                                let h_dragging = h_resp.dragged();
                                                let _ = h_resp.on_hover_cursor(CursorIcon::ResizeHorizontal);
                                                ui.painter().rect_filled(h_rect, Rounding::same(4.0), Color32::WHITE);
                                                ui.painter().line_segment(
                                                    [Pos2::new(hx, h_rect.top() + 7.0), Pos2::new(hx, h_rect.bottom() - 7.0)],
                                                    Stroke::new(1.4_f32, grip_col),
                                                );
                                                let cur_t = if is_start { state.trim_start_secs } else { state.trim_end_secs };
                                                paint_timecode_pill(
                                                    ctx,
                                                    Id::new(("ed_trim_tip", is_start)),
                                                    Pos2::new(hx, h_rect.top() - 4.0),
                                                    cur_t,
                                                    h_dragging,
                                                );
                                            }
                                        }

                                        if audio_tracks.is_empty() {
                                            ui.label(
                                                RichText::new(tr_ui("Loading audio tracks..."))
                                                    .size(11.0)
                                                    .color(text_dim()),
                                            );
                                        } else {
                                            for tr in &audio_tracks {
                                                let is_muted = state.edit_muted_tracks.contains(&tr.track_idx);
                                                let mut tr_splits = state.edit_split_points.clone();
                                                for &(ti, sp) in &state.edit_audio_split_points {
                                                    if ti == tr.track_idx {
                                                        tr_splits.push(sp);
                                                    }
                                                }
                                                let aud_segs = compute_timeline_segments(
                                                    state.trim_start_secs,
                                                    state.trim_end_secs,
                                                    &state.edit_cut_ranges,
                                                    &tr_splits,
                                                );
                                                let (aud_row_r, _) = ui.allocate_exact_size(
                                                    Vec2::new(track_area.width(), 24.0),
                                                    Sense::hover(),
                                                );
                                                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(aud_row_r), |ui| {
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 6.0;
                                                    let tr_lbl = tr_ui(&tr.label);
                                                    let m_lbl = if is_muted {
                                                        format!("{tr_lbl} {}", tr_ui("(Muted)"))
                                                    } else {
                                                        tr_lbl.to_owned()
                                                    };
                                                    let (mb_r, mb_resp) = ui.allocate_exact_size(
                                                        Vec2::new(112.0, 24.0),
                                                        Sense::click(),
                                                    );
                                                    let mb_bg = if is_muted {
                                                        Color32::from_rgba_unmultiplied(244, 63, 94, 34)
                                                    } else if mb_resp.hovered() {
                                                        ed_neutral(Color32::from_rgb(36, 36, 40), Color32::from_rgb(34, 37, 46))
                                                    } else {
                                                        ed_neutral(Color32::from_rgb(27, 27, 30), Color32::from_rgb(27, 30, 38))
                                                    };
                                                    ui.painter().rect_filled(mb_r, Rounding::same(6.0), mb_bg);
                                                    let ic_r = Rect::from_center_size(
                                                        Pos2::new(mb_r.left() + 13.0, mb_r.center().y),
                                                        Vec2::splat(13.0),
                                                    );
                                                    paint_icon(
                                                        ui.painter(),
                                                        ic_r,
                                                        UiIcon::Speaker,
                                                        if is_muted { Color32::from_rgb(244, 63, 94) } else { ac },
                                                    );
                                                    ui.painter().text(
                                                        Pos2::new(mb_r.left() + 24.0, mb_r.center().y),
                                                        egui::Align2::LEFT_CENTER,
                                                        m_lbl,
                                                        FontId::proportional(11.0),
                                                        if is_muted { Color32::from_rgb(244, 63, 94) } else { text_primary() },
                                                    );
                                                    if mb_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                        if let Some(pos) = state.edit_muted_tracks.iter().position(|&x| x == tr.track_idx) {
                                                            state.edit_muted_tracks.remove(pos);
                                                        } else {
                                                            state.edit_muted_tracks.push(tr.track_idx);
                                                        }
                                                        edit_changed = true;
                                                    }
                                                    let is_solo = state.edit_solo_track == Some(tr.track_idx);
                                                    let (sr, sresp) = ui.allocate_exact_size(
                                                        Vec2::new(22.0, 24.0),
                                                        Sense::click(),
                                                    );
                                                    ui.painter().rect_filled(
                                                        sr,
                                                        Rounding::same(6.0),
                                                        if is_solo {
                                                            Color32::from_rgba_unmultiplied(ac.r(), ac.g(), ac.b(), 54)
                                                        } else if sresp.hovered() {
                                                            ed_neutral(Color32::from_rgb(36, 36, 40), Color32::from_rgb(34, 37, 46))
                                                        } else {
                                                            ed_neutral(Color32::from_rgb(27, 27, 30), Color32::from_rgb(27, 30, 38))
                                                        },
                                                    );
                                                    ui.painter().text(
                                                        sr.center(),
                                                        egui::Align2::CENTER_CENTER,
                                                        "S",
                                                        FontId::proportional(11.0),
                                                        if is_solo { ac } else { text_muted() },
                                                    );
                                                    if sresp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                        state.edit_solo_track = if is_solo {
                                                            None
                                                        } else {
                                                            Some(tr.track_idx)
                                                        };
                                                        edit_changed = true;
                                                    }
                                                    let mut pct = ((state
                                                        .edit_track_volumes
                                                        .get(&tr.track_idx)
                                                        .copied()
                                                        .unwrap_or(1.0)
                                                        * 100.0)
                                                        .round()
                                                        as u32)
                                                        .clamp(0, 150);
                                                    let (sl_r, _) = ui.allocate_exact_size(
                                                        Vec2::new(58.0, 20.0),
                                                        Sense::hover(),
                                                    );
                                                    let sl = ui.allocate_new_ui(
                                                        egui::UiBuilder::new().max_rect(sl_r),
                                                        |ui| {
                                                            ui.spacing_mut().slider_width = 44.0;
                                                            ui.add_sized(
                                                                Vec2::new(58.0, 20.0),
                                                                egui::Slider::new(&mut pct, 0..=150)
                                                                    .show_value(false),
                                                            )
                                                        },
                                                    ).inner;
                                                    if sl.changed() {
                                                        state.edit_track_volumes.insert(
                                                            tr.track_idx,
                                                            pct as f32 / 100.0,
                                                        );
                                                        edit_changed = true;
                                                    }

                                                    let wf_w = shared_track_w;
                                                    let wf_r = Rect::from_min_size(
                                                        Pos2::new(shared_track_left, aud_row_r.top()),
                                                        Vec2::new(wf_w, 24.0),
                                                    );
                                                    ui.painter().rect_filled(
                                                        wf_r,
                                                        Rounding::same(6.0),
                                                        Color32::from_rgb(16, 16, 19),
                                                    );
                                                    let gap = if aud_segs.len() > 1 { 2.0_f32 } else { 0.0 };
                                                    for &(ss, se) in &aud_segs {
                                                        let x0 = wf_r.left() + ((ss / dur).clamp(0.0, 1.0)) * wf_w + gap * 0.5;
                                                        let x1 = wf_r.left() + ((se / dur).clamp(0.0, 1.0)) * wf_w - gap * 0.5;
                                                        if x1 <= x0 + 2.0 {
                                                            continue;
                                                        }
                                                        let seg_r = Rect::from_min_max(Pos2::new(x0, wf_r.top() + 1.0), Pos2::new(x1, wf_r.bottom() - 1.0));
                                                        let seg_muted = is_muted || state.edit_audio_mute_ranges.iter().any(|&(ti, ms, me)| {
                                                            ti == tr.track_idx && ss >= ms - 0.05 && se <= me + 0.05
                                                        });
                                                        let is_sel = state
                                                            .edit_selected_aud_seg
                                                            .map(|(ti, a, b)| ti == tr.track_idx && (a - ss).abs() < 0.05 && (b - se).abs() < 0.05)
                                                            .unwrap_or(false);
                                                        ui.painter().rect_filled(
                                                            seg_r,
                                                            Rounding::same(5.0),
                                                            if seg_muted {
                                                                ed_neutral(Color32::from_rgb(22, 22, 25), Color32::from_rgb(22, 23, 28))
                                                            } else {
                                                                ed_neutral(Color32::from_rgb(27, 27, 30), Color32::from_rgb(25, 27, 34))
                                                            },
                                                        );
                                                        let seg_w = seg_r.width();
                                                        let nb = ((seg_w / 4.5).floor() as usize).clamp(4, 128);
                                                        for bi in 0..nb {
                                                            let bx = seg_r.left() + 3.0 + ((bi as f32 + 0.5) / nb as f32) * (seg_w - 6.0).max(1.0);
                                                            let bt = ss + ((bi as f32 + 0.5) / nb as f32) * (se - ss);
                                                            let pi = (((bt / dur).clamp(0.0, 0.999)) * tr.peaks.len() as f32) as usize;
                                                            let amp = tr.peaks.get(pi).copied().unwrap_or(0.1);
                                                            let hh = (amp * 8.5).max(1.5);
                                                            let col = if seg_muted {
                                                                Color32::from_rgba_unmultiplied(255, 255, 255, 28)
                                                            } else {
                                                                Color32::from_rgba_unmultiplied(ac.r(), ac.g(), ac.b(), 185)
                                                            };
                                                            ui.painter().line_segment(
                                                                [Pos2::new(bx, seg_r.center().y - hh), Pos2::new(bx, seg_r.center().y + hh)],
                                                                Stroke::new(1.8_f32, col),
                                                            );
                                                        }
                                                        if is_sel {
                                                            ui.painter().rect_stroke(
                                                                seg_r,
                                                                Rounding::same(5.0),
                                                                Stroke::new(1.5_f32, ac),
                                                            );
                                                        }
                                                        let resp = ui.interact(seg_r, Id::new(("aud_seg", tr.track_idx, (ss * 100.0) as i32)), Sense::click());
                                                        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                            state.edit_selected_aud_seg = if is_sel { None } else { Some((tr.track_idx, ss, se)) };
                                                            state.edit_selected_vid_seg = None;
                                                        }
                                                    }
                                                    let ph_x = wf_r.left() + (smooth_pos / dur).clamp(0.0, 1.0) * wf_w;
                                                    ui.painter().line_segment(
                                                        [Pos2::new(ph_x, wf_r.top()), Pos2::new(ph_x, wf_r.bottom())],
                                                        Stroke::new(1.4_f32, ac),
                                                    );
                                                });
                                                });
                                            }
                                        }
                                    });
                                if edit_changed {
                                    if let Some(d) = &state.decoder {
                                        let track_cnt = audio_tracks.len();
                                        d.set_edit_state(
                                            state.effective_muted_tracks(track_cnt),
                                            state.edit_audio_mute_ranges.clone(),
                                            state.edit_cut_ranges.clone(),
                                        );
                                        d.set_track_volumes(
                                            state.active_stem_gains_vec(track_cnt),
                                        );
                                    }
                                }
                                }
                            }

                            ui.add_space(10.0);
                            let lang = state.snapshot.config.language;
                            let medal_btn = is_medal_theme();
                            let is_trimmed = state.trim_start_secs > 0.05
                                || (dur - state.trim_end_secs) > 0.05;
                            let has_edits = is_trimmed
                                || !state.edit_muted_tracks.is_empty()
                                || !state.edit_track_volumes.is_empty()
                                || state.edit_solo_track.is_some()
                                || !state.edit_cut_ranges.is_empty()
                                || !state.edit_audio_mute_ranges.is_empty();
                            let save_vis = ui.ctx().animate_bool_with_time(
                                Id::new(("save_trim_vis", clip.id)),
                                has_edits,
                                0.18,
                            );
                            let wrap_save = save_vis > 0.02 && ui.available_width() < 710.0;
                            let mut clicked_copy = false;
                            let mut clicked_overwrite = false;

                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;

                                if editor_enabled {
                                    let ed_on = state.modal_editor_open;
                                    if modal_action_pill(
                                        ui,
                                        UiIcon::Edit,
                                        rewind::i18n::tr(lang, "Edit"),
                                        if ed_on { contrasting_fg(ac) } else { text_primary() },
                                        if ed_on {
                                            ac
                                        } else if medal_btn {
                                            pill_bg()
                                        } else {
                                            Color32::TRANSPARENT
                                        },
                                        Color32::TRANSPARENT,
                                        if ed_on {
                                            contrasting_fg(ac)
                                        } else if medal_btn {
                                            text_primary()
                                        } else {
                                            text_muted()
                                        },
                                    ) {
                                        state.modal_editor_open = !state.modal_editor_open;
                                    }
                                } else {
                                    let fav_lbl = rewind::i18n::tr(
                                        lang,
                                        if clip.favorite { "Favorited" } else { "Favorite" },
                                    );
                                    if modal_action_pill(
                                        ui,
                                        if clip.favorite {
                                            UiIcon::StarFilled
                                        } else {
                                            UiIcon::StarOutline
                                        },
                                        fav_lbl,
                                        if clip.favorite { STAR_GOLD } else { text_primary() },
                                        if clip.favorite {
                                            Color32::from_rgba_unmultiplied(250, 204, 21, 24)
                                        } else {
                                            Color32::TRANSPARENT
                                        },
                                        Color32::TRANSPARENT,
                                        if clip.favorite { STAR_GOLD } else { text_muted() },
                                    ) {
                                        state.dispatch_ipc(
                                            IpcRequest::ToggleFavorite { id: clip.id },
                                            now_secs,
                                        );
                                    }
                                }

                                if modal_action_pill(
                                    ui,
                                    UiIcon::Library,
                                    if medal_btn { "Copy" } else { rewind::i18n::tr(lang, "Copy Video") },
                                    text_primary(),
                                    if medal_btn { pill_bg() } else { Color32::TRANSPARENT },
                                    Color32::TRANSPARENT,
                                    if medal_btn { text_primary() } else { text_muted() },
                                ) {
                                    let track_cnt = audio_tracks.len();
                                    let custom_mix = track_cnt > 1
                                        && (!state.edit_muted_tracks.is_empty()
                                            || !state.edit_track_volumes.is_empty()
                                            || state.edit_solo_track.is_some());
                                    if custom_mix {
                                        let clip_id = clip.id;
                                        let clip_fp = clip.file_path.clone();
                                        let t_start = state.trim_start_secs;
                                        let t_end = state.trim_end_secs;
                                        let cuts = state.edit_cut_ranges.clone();
                                        let amutes = state.edit_audio_mute_ranges.clone();
                                        let mt = state.effective_muted_tracks(track_cnt);
                                        let tv = state.active_stem_gains_vec(track_cnt);
                                        state.status_banner = Some((
                                            "Preparing mixed video for clipboard...".to_owned(),
                                            now_secs,
                                        ));
                                        std::thread::spawn(move || {
                                            let temp_dir = std::env::temp_dir();
                                            let mut prior: Vec<(std::time::SystemTime, std::path::PathBuf)> =
                                                std::fs::read_dir(&temp_dir)
                                                    .ok()
                                                    .into_iter()
                                                    .flatten()
                                                    .flatten()
                                                    .filter_map(|e| {
                                                        let name = e.file_name();
                                                        let ns = name.to_string_lossy();
                                                        if ns.starts_with("rewind_copy_") && ns.ends_with(".mp4") {
                                                            let m = e
                                                                .metadata()
                                                                .and_then(|md| md.modified())
                                                                .unwrap_or(std::time::UNIX_EPOCH);
                                                            Some((m, e.path()))
                                                        } else {
                                                            None
                                                        }
                                                    })
                                                    .collect();
                                            prior.sort_by_key(|(t, _)| *t);
                                            if prior.len() > 1 {
                                                for (_, old_p) in &prior[..prior.len() - 1] {
                                                    let _ = std::fs::remove_file(old_p);
                                                }
                                            }
                                            let unix_secs = std::time::SystemTime::now()
                                                .duration_since(std::time::UNIX_EPOCH)
                                                .map(|d| d.as_secs())
                                                .unwrap_or(0);
                                            let tmp = temp_dir.join(format!(
                                                "rewind_copy_{clip_id}_{unix_secs}.mp4"
                                            ));
                                            let spec = rewind::remuxer::ClipEditSpec {
                                                start_secs: t_start,
                                                end_secs: t_end,
                                                vertical_9_16: false,
                                                cut_ranges: &cuts,
                                                muted_audio_tracks: &mt,
                                                audio_mute_ranges: &amutes,
                                                track_volumes: &tv,
                                                cancel: None,
                                            };
                                            let target = if rewind::remuxer::edit_mp4_lossless(
                                                std::path::Path::new(&clip_fp),
                                                &tmp,
                                                &spec,
                                            )
                                            .is_ok()
                                            {
                                                tmp.to_string_lossy().into_owned()
                                            } else {
                                                clip_fp
                                            };
                                            let _ = copy_file_to_clipboard(&target);
                                        });
                                    } else if copy_file_to_clipboard(&clip.file_path) {
                                        state.status_banner = Some((
                                            "Copied video file to clipboard".to_owned(),
                                            now_secs,
                                        ));
                                    } else {
                                        state.status_banner = Some((
                                            "Failed to copy video to clipboard".to_owned(),
                                            now_secs,
                                        ));
                                    }
                                }

                                let enc_busy = state.export_progress.is_some();
                                let trim = if is_trimmed {
                                    Some((state.trim_start_secs, state.trim_end_secs))
                                } else {
                                    None
                                };
                                export_split_pill(
                                    ui,
                                    state,
                                    &clip,
                                    trim,
                                    !enc_busy,
                                    now_secs,
                                );

                                if save_vis > 0.02 && !wrap_save {
                                    let save_fg = Color32::from_rgb(14, 18, 26);
                                    let can_save = save_vis > 0.5;
                                    ui.scope(|ui| {
                                        ui.multiply_opacity(save_vis);
                                        let copy_lbl = if editor_enabled {
                                            tr_ui("Save as Copy")
                                        } else {
                                            tr_ui("Save Trim")
                                        };
                                        clicked_copy = modal_action_pill_sized(
                                            ui,
                                            UiIcon::Library,
                                            copy_lbl,
                                            save_fg,
                                            Color32::WHITE,
                                            Color32::TRANSPARENT,
                                            save_fg,
                                            can_save,
                                            None,
                                            None,
                                        );
                                        clicked_overwrite = modal_action_pill_sized(
                                            ui,
                                            UiIcon::Check,
                                            tr_ui("Save & Replace"),
                                            save_fg,
                                            Color32::WHITE,
                                            Color32::TRANSPARENT,
                                            save_fg,
                                            can_save,
                                            None,
                                            None,
                                        );
                                    });
                                }

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let del_col = Color32::from_rgb(244, 63, 94);
                                    if hold_confirm_pill(
                                        ui,
                                        Id::new(("modal_del_hold", clip.id)),
                                        Some(UiIcon::Trash),
                                        rewind::i18n::tr(lang, "Delete"),
                                        del_col,
                                        if medal_btn {
                                            Color32::from_rgba_unmultiplied(239, 68, 68, 26)
                                        } else {
                                            Color32::TRANSPARENT
                                        },
                                        Some(108.0),
                                    ) {
                                        deleted_in_modal = true;
                                    }
                                });
                            });

                            if save_vis > 0.02 && wrap_save {
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let save_fg = Color32::from_rgb(14, 18, 26);
                                    let can_save = save_vis > 0.5;
                                    ui.scope(|ui| {
                                        ui.multiply_opacity(save_vis);
                                        let copy_lbl = if editor_enabled {
                                            tr_ui("Save as Copy")
                                        } else {
                                            tr_ui("Save Trim")
                                        };
                                        clicked_copy = modal_action_pill_sized(
                                            ui,
                                            UiIcon::Library,
                                            copy_lbl,
                                            save_fg,
                                            Color32::WHITE,
                                            Color32::TRANSPARENT,
                                            save_fg,
                                            can_save,
                                            None,
                                            None,
                                        );
                                        clicked_overwrite = modal_action_pill_sized(
                                            ui,
                                            UiIcon::Check,
                                            tr_ui("Save & Replace"),
                                            save_fg,
                                            Color32::WHITE,
                                            Color32::TRANSPARENT,
                                            save_fg,
                                            can_save,
                                            None,
                                            None,
                                        );
                                    });
                                });
                            }

                            if clicked_copy {
                                let cid = clip.id;
                                let s = state.trim_start_secs;
                                let e = state.trim_end_secs;
                                let track_cnt = audio_tracks.len();
                                let mt = state.effective_muted_tracks(track_cnt);
                                let tv = state.active_stem_gains_vec(track_cnt);
                                let cr = state.edit_cut_ranges.clone();
                                let amr = state.edit_audio_mute_ranges.clone();
                                state.dispatch_ipc(
                                    IpcRequest::TrimClip {
                                        id: cid,
                                        start_secs: s,
                                        end_secs: e,
                                        vertical_9_16: false,
                                        overwrite: false,
                                        muted_audio_tracks: mt,
                                        cut_ranges: cr,
                                        audio_mute_ranges: amr,
                                        track_volumes: tv,
                                    },
                                    now_secs,
                                );
                                if editor_enabled {
                                    state.close_clip_modal();
                                }
                            } else if clicked_overwrite {
                                state.trim_replace_confirm = Some(clip.id);
                            }
                        });
                    });
                });
            });

            let prev_tip = tr_ui("Previous clip").to_owned();
            let next_tip = tr_ui("Next clip").to_owned();
            if nav_chevron_button_at(
                ui,
                "modal_nav_prev",
                prev_rect,
                false,
                &prev_tip,
                prev_clip_id.is_some(),
                1.0,
                overlay_rect,
            ) && !modal_blocked
            {
                if let Some(pid) = prev_clip_id {
                    let _ = try_nav_clip_id(ctx, state, pid, now_secs, has_unsaved_edits);
                }
            }
            if nav_chevron_button_at(
                ui,
                "modal_nav_next",
                next_rect,
                true,
                &next_tip,
                next_clip_id.is_some(),
                1.0,
                overlay_rect,
            ) && !modal_blocked
            {
                if let Some(nid) = next_clip_id {
                    let _ = try_nav_clip_id(ctx, state, nid, now_secs, has_unsaved_edits);
                }
            }

            let can_backdrop_close = (now_secs - state.modal_opened_at) > 0.20
                && !state.edit_discard_prompt_open
                && state.active_popup == ActivePopup::None;
            let clicked_outside = can_backdrop_close
                && ctx.input(|i| {
                    i.pointer.primary_clicked()
                        && i.pointer
                            .interact_pos()
                            .map(|p| {
                                overlay_rect.contains(p)
                                    && !modal_rect.contains(p)
                                    && !prev_rect.contains(p)
                                    && !next_rect.contains(p)
                            })
                            .unwrap_or(false)
                });
            if clicked_outside {
                should_close = true;
            }
        });

    if deleted_in_modal {
        delete_clip_from_modal(ctx, state, clip.id, next_clip_id, prev_clip_id, now_secs);
        return;
    }
    if should_close {
        if has_unsaved_edits {
            state.edit_discard_prompt_open = true;
        } else {
            state.close_clip_modal();
            return;
        }
    }
    }

    if state.trim_replace_confirm == Some(clip.id) {
        egui::Area::new(Id::new("clip_trim_replace_confirm_popup"))
            .order(Order::Tooltip)
            .fixed_pos(screen.left_top())
            .show(ctx, |ui| {
                ui.set_min_size(screen.size());
                ui.set_max_size(screen.size());
                let _ = ui.interact(screen, Id::new("trim_replace_backdrop"), Sense::click());
                ui.painter().rect_filled(
                    screen,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(6, 8, 13, 170),
                );
                let pop_sz = Vec2::new(340.0, 140.0);
                let pop_rect = Rect::from_center_size(screen.center(), pop_sz);
                ui.painter().rect_filled(pop_rect, Rounding::same(10.0), Color32::from_rgb(20, 22, 28));
                ui.painter().rect_stroke(
                    pop_rect,
                    Rounding::same(10.0),
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 28)),
                );
                ui.allocate_new_ui(
                    egui::UiBuilder::new().max_rect(pop_rect.shrink2(Vec2::new(18.0, 16.0))),
                    |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 8.0;
                            ui.label(
                                RichText::new(tr_ui("Save & Replace"))
                                    .size(15.0)
                                    .strong()
                                    .color(text_primary()),
                            );
                            ui.label(
                                RichText::new(tr_ui(
                                    "Replace the original clip? This cannot be undone.",
                                ))
                                .size(12.0)
                                .color(text_muted()),
                            );
                            ui.add_space(10.0);
                            let btn_w = ((304.0_f32 - 8.0) * 0.5).floor();
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if modal_action_pill_sized(
                                    ui,
                                    UiIcon::Close,
                                    tr_ui("Cancel"),
                                    text_primary(),
                                    Color32::from_rgb(32, 35, 44),
                                    Color32::TRANSPARENT,
                                    text_muted(),
                                    true,
                                    None,
                                    Some(btn_w),
                                ) {
                                    state.trim_replace_confirm = None;
                                }
                                if modal_action_pill_sized(
                                    ui,
                                    UiIcon::Check,
                                    tr_ui("Save & Replace"),
                                    contrasting_fg(ac),
                                    ac,
                                    Color32::TRANSPARENT,
                                    contrasting_fg(ac),
                                    true,
                                    None,
                                    Some(btn_w),
                                ) {
                                    let cid = clip.id;
                                    let s = state.trim_start_secs;
                                    let e = state.trim_end_secs;
                                    let track_cnt = audio_tracks.len();
                                    let mt = state.effective_muted_tracks(track_cnt);
                                    let tv = state.active_stem_gains_vec(track_cnt);
                                    let cr = state.edit_cut_ranges.clone();
                                    let amr = state.edit_audio_mute_ranges.clone();
                                    if let Some(old) = state.decoder.take() {
                                        drop(old);
                                    }
                                    state.player_texture = None;
                                    state.invalidate_thumb_cache(&clip.thumb_path);
                                    state.trim_replace_confirm = None;
                                    state.dispatch_ipc(
                                        IpcRequest::TrimClip {
                                            id: cid,
                                            start_secs: s,
                                            end_secs: e,
                                            vertical_9_16: false,
                                            overwrite: true,
                                            muted_audio_tracks: mt,
                                            cut_ranges: cr,
                                            audio_mute_ranges: amr,
                                            track_volumes: tv,
                                        },
                                        now_secs,
                                    );
                                    state.close_clip_modal();
                                }
                            });
                        });
                    },
                );
            });
    }

    if state.edit_discard_prompt_open {
        egui::Area::new(Id::new("clip_edit_discard_popup"))
            .order(Order::Tooltip)
            .fixed_pos(screen.left_top())
            .show(ctx, |ui| {
                ui.set_min_size(screen.size());
                ui.set_max_size(screen.size());
                let _ = ui.interact(screen, Id::new("edit_discard_backdrop"), Sense::click());
                ui.painter().rect_filled(
                    screen,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(6, 8, 13, 170),
                );
                let pop_sz = Vec2::new(360.0, 144.0);
                let pop_rect = Rect::from_center_size(screen.center(), pop_sz);
                ui.painter().rect_filled(pop_rect, Rounding::same(10.0), Color32::from_rgb(20, 22, 28));
                ui.painter().rect_stroke(
                    pop_rect,
                    Rounding::same(10.0),
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 28)),
                );
                ui.allocate_new_ui(
                    egui::UiBuilder::new().max_rect(pop_rect.shrink2(Vec2::new(18.0, 16.0))),
                    |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 8.0;
                            ui.label(
                                RichText::new(tr_ui("Unsaved edits"))
                                    .size(15.0)
                                    .strong()
                                    .color(text_primary()),
                            );
                            ui.label(
                                RichText::new(tr_ui(
                                    "You have unsaved changes to this clip. Continue editing or exit?",
                                ))
                                .size(12.0)
                                .color(text_muted()),
                            );
                            ui.add_space(10.0);
                            let btn_w = ((324.0_f32 - 8.0) * 0.5).floor();
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if modal_action_pill_sized(
                                    ui,
                                    UiIcon::Edit,
                                    "Continue Editing",
                                    contrasting_fg(ac),
                                    ac,
                                    Color32::TRANSPARENT,
                                    contrasting_fg(ac),
                                    true,
                                    None,
                                    Some(btn_w),
                                ) {
                                    state.edit_discard_prompt_open = false;
                                }
                                let ex_col = Color32::from_rgb(244, 63, 94);
                                if modal_action_pill_sized(
                                    ui,
                                    UiIcon::Close,
                                    "Exit",
                                    ex_col,
                                    Color32::from_rgba_unmultiplied(244, 63, 94, 24),
                                    Color32::TRANSPARENT,
                                    ex_col,
                                    true,
                                    None,
                                    Some(btn_w),
                                ) {
                                    state.edit_discard_prompt_open = false;
                                    state.close_clip_modal();
                                }
                            });
                        });
                    },
                );
            });
    }
}

fn render_daemon_connecting_overlay(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    now_secs: f64,
) {
    let connecting = !state.snapshot_loaded || state.restarting_from_pid.is_some();
    if connecting {
        state.daemon_connecting_since.get_or_insert(now_secs);
    } else {
        state.daemon_connecting_since = None;
    }
    let waited = if connecting {
        now_secs - state.daemon_connecting_since.unwrap_or(now_secs)
    } else {
        0.0
    };
    let fade = ctx.animate_bool_with_time(
        Id::new("daemon_connecting_visible"),
        connecting,
        0.18,
    );
    if fade <= 0.001 {
        return;
    }

    let sub_text = if waited < 15.0 {
        tr_ui("Starting the capture engine…")
    } else if waited < 30.0 {
        tr_ui("Still waiting for rewind-daemon…")
    } else {
        tr_ui("Still waiting for rewind-daemon; it may need a restart")
    };
    let sweep = if waited < 15.0 { 0.9 } else { 0.55 };

    let ac = ThemeAccent::from_config(&state.snapshot.config).color();
    let screen = ctx.screen_rect();
    let box_rect = Rect::from_center_size(screen.center(), Vec2::new(260.0, 136.0));

    egui::Area::new(Id::new("daemon_connecting_overlay"))
        .order(Order::Foreground)
        .fixed_pos(screen.left_top())
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            ui.set_opacity(fade);
            let _ = ui.interact(
                screen,
                Id::new("daemon_connecting_backdrop"),
                Sense::click_and_drag(),
            );
            ui.painter().rect_filled(
                screen,
                Rounding::ZERO,
                Color32::from_rgba_unmultiplied(6, 8, 13, (170.0 * fade) as u8),
            );

            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(box_rect), |ui| {
                ui.vertical_centered(|ui| {
                    if let Some(tex) = &state.app_icon_texture {
                        let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                        ui.painter().image(
                            tex.id(),
                            ic_r,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::from_rgba_unmultiplied(255, 255, 255, (150.0 * fade) as u8),
                        );
                        ui.add_space(12.0);
                    }
                    ui.label(
                        RichText::new(tr_ui("Connecting to daemon"))
                            .size(15.0)
                            .strong()
                            .color(text_primary()),
                    );
                    ui.add_space(4.0);
                    let (sub_rect, _) =
                        ui.allocate_exact_size(Vec2::new(260.0, 32.0), Sense::hover());
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(sub_rect), |ui| {
                        ui.vertical_centered(|ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(sub_text).size(12.0).color(text_muted()),
                                )
                                .wrap(),
                            );
                        });
                    });
                    ui.add_space(14.0);

                    let (track, _) =
                        ui.allocate_exact_size(Vec2::new(220.0, 4.0), Sense::hover());
                    ui.painter().rect_filled(
                        track,
                        Rounding::same(2.0),
                        Color32::from_rgba_unmultiplied(255, 255, 255, (20.0 * fade) as u8),
                    );
                    let phase = ((now_secs as f32) * sweep).rem_euclid(1.0);
                    let e = phase * phase * (3.0 - 2.0 * phase);
                    let band_w = track.width() * 0.35;
                    let band_x = track.left() + (-0.35 + 1.35 * e) * track.width();
                    let band = Rect::from_min_size(
                        Pos2::new(band_x, track.top()),
                        Vec2::new(band_w, track.height()),
                    );
                    let clipped = ui.painter().with_clip_rect(track);
                    clipped.rect_filled(
                        band,
                        Rounding::same(2.0),
                        Color32::from_rgba_unmultiplied(
                            ac.r(),
                            ac.g(),
                            ac.b(),
                            (200.0 * fade) as u8,
                        ),
                    );
                });
            });
        });

    if fade > 0.01 || connecting {
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    }
}

fn render_mandatory_update_modal(ctx: &egui::Context, state: &mut RewindUiState) {
    let (info, is_downloading, err_msg) = match &state.update_status {
        UpdateStatus::Available(info) => (info.clone(), false, None),
        UpdateStatus::Downloading(info) => (info.clone(), true, None),
        UpdateStatus::Error(info, err) => (info.clone(), false, Some(err.clone())),
        _ => return,
    };

    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let ac = accent.color();
    let screen = ctx.screen_rect();
    let modal_w = 480.0_f32.min(screen.width() - 48.0);
    let modal_h = 316.0_f32;
    let modal_rect = Rect::from_center_size(screen.center(), Vec2::new(modal_w, modal_h));

    egui::Area::new(Id::new("mandatory_update_overlay"))
        .order(Order::Foreground)
        .fixed_pos(screen.left_top())
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            let _ = ui.interact(screen, Id::new("mandatory_update_backdrop"), Sense::click());
            ui.painter().rect_filled(
                screen,
                Rounding::ZERO,
                Color32::from_rgba_unmultiplied(8, 8, 10, 210),
            );

            ui.painter().rect_filled(
                modal_rect,
                Rounding::same(14.0),
                Color32::from_rgba_unmultiplied(20, 20, 22, 250),
            );
            ui.painter().rect_stroke(
                modal_rect,
                Rounding::same(14.0),
                Stroke::new(1.2_f32, ac),
            );

            ui.allocate_new_ui(
                egui::UiBuilder::new().max_rect(modal_rect.shrink2(Vec2::new(24.0, 22.0))),
                |ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                            if let Some(tex) = &state.app_icon_texture {
                                ui.painter().image(
                                    tex.id(),
                                    ic_r,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            }
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(format!("Update Required  •  {}", info.tag_name))
                                    .size(17.0)
                                    .strong()
                                    .color(text_primary()),
                            );
                        });
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!(
                                "A newer Rewind release ({}) is available on GitHub (installed: v{CURRENT_VERSION}). Update to continue.",
                                info.tag_name
                            ))
                            .size(13.0)
                            .color(text_muted()),
                        );
                        ui.add_space(12.0);

                        egui::Frame::none()
                            .fill(Color32::from_rgba_unmultiplied(28, 28, 30, 220))
                            .stroke(Stroke::new(1.0_f32, border_col()))
                            .rounding(Rounding::same(8.0))
                            .inner_margin(Margin::symmetric(12.0, 10.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.set_min_height(74.0);
                                let preview = if info.notes.trim().is_empty() {
                                    "Includes latest capture, audio/video sync, and stability fixes."
                                } else {
                                    info.notes.trim()
                                };
                                ui.label(
                                    RichText::new(truncate_text(preview, 220))
                                        .size(12.0)
                                        .color(text_primary()),
                                );
                            });

                        if let Some(err) = err_msg {
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(err)
                                    .size(12.0)
                                    .color(Color32::from_rgb(244, 63, 94)),
                            );
                        }

                        ui.add_space(10.0);

                        ui.label(
                            RichText::new(tr_ui(
                                "Binaries are unsigned and updates are verified by SHA-256 digest only.",
                            ))
                            .size(11.0)
                            .color(text_dim()),
                        );

                        ui.add_space(12.0);

                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let upd_lbl = if is_downloading {
                                "Downloading Installer..."
                            } else {
                                "Update Now"
                            };
                            let save_fg = contrasting_fg(ac);
                            if modal_action_pill(
                                ui,
                                UiIcon::Check,
                                upd_lbl,
                                save_fg,
                                ac,
                                ac,
                                save_fg,
                            ) && !is_downloading
                            {
                                state.start_update_install(info.clone());
                            }

                            if modal_action_pill(
                                ui,
                                UiIcon::Link,
                                "Open Releases Page",
                                text_primary(),
                                pill_bg(),
                                border_col(),
                                text_muted(),
                            ) {
                                open_url(&info.html_url);
                            }
                        });
                    });
                },
            );
        });
}

fn export_cap_chip(ui: &mut Ui, label: &str, selected: bool, accent: ThemeAccent) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(52.0, 22.0), Sense::click());
    let bg = if selected {
        accent.color()
    } else if resp.hovered() {
        card_hover()
    } else {
        pill_bg()
    };
    let fg = if selected {
        contrasting_fg(accent.color())
    } else {
        text_muted()
    };
    ui.painter().rect_filled(rect, Rounding::same(6.0), bg);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(11.0),
        fg,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn hold_confirm_pill(
    ui: &mut Ui,
    id: Id,
    icon: Option<UiIcon>,
    label: &str,
    fg: Color32,
    base_bg: Color32,
    fixed_w: Option<f32>,
) -> bool {
    let text_w = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(12.0), fg)
        .size()
        .x;
    let icon_w = if icon.is_some() { 20.0 } else { 0.0 };
    let w = fixed_w.unwrap_or((icon_w + text_w + 26.0).max(88.0));
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click_and_drag());
    let (mut hold_t, mut fired) = ui
        .ctx()
        .data(|d| d.get_temp::<(f32, bool)>(id))
        .unwrap_or((0.0, false));
    let dt = ui.input(|i| i.stable_dt).clamp(0.001, 0.05);
    let mut confirmed = false;
    if resp.is_pointer_button_down_on() {
        hold_t = (hold_t + dt / 0.65).min(1.0);
        ui.ctx().request_repaint();
        if hold_t >= 1.0 && !fired {
            fired = true;
            confirmed = true;
        }
    } else {
        if hold_t > 0.001 {
            hold_t = (hold_t - dt * 2.8).max(0.0);
            ui.ctx().request_repaint();
        } else {
            hold_t = 0.0;
        }
        fired = false;
    }
    ui.ctx().data_mut(|d| d.insert_temp(id, (hold_t, fired)));

    let bg = if resp.hovered() && hold_t <= 0.01 {
        Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 32)
    } else {
        base_bg
    };
    ui.painter().rect_filled(rect, Rounding::same(8.0), bg);
    if hold_t > 0.01 {
        let fill_r = Rect::from_min_max(
            rect.min,
            Pos2::new(rect.left() + rect.width() * hold_t, rect.bottom()),
        );
        ui.painter()
            .with_clip_rect(fill_r)
            .rect_filled(rect, Rounding::same(8.0), fg);
    }
    ui.painter().rect_stroke(
        rect,
        Rounding::same(8.0),
        Stroke::new(1.0_f32, fg.gamma_multiply(0.65)),
    );
    let content_fg = if hold_t > 0.55 { Color32::WHITE } else { fg };
    let start_x = rect.center().x - (icon_w + text_w) * 0.5;
    if let Some(ic) = icon {
        let ic_rect = Rect::from_center_size(
            Pos2::new(start_x + 6.5, rect.center().y),
            Vec2::splat(13.0),
        );
        paint_icon(ui.painter(), ic_rect, ic, content_fg);
    }
    ui.painter().text(
        Pos2::new(start_x + icon_w, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.0),
        content_fg,
    );
    let _ = resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tr_ui("Hold to confirm"));
    confirmed
}

/// Split pill: the label runs the last-used preset, the chevron opens an
/// upward popover with every built-in preset and a live output preview.
fn export_split_pill(
    ui: &mut Ui,
    state: &mut RewindUiState,
    clip: &ClipRecord,
    trim_range: Option<(f32, f32)>,
    enabled: bool,
    now_secs: f64,
) {
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let ac = accent.color();
    let custom_cap_mb = state.snapshot.config.custom_export_cap_mb;
    let last_preset = state.last_export_preset();
    let medal = is_medal_theme();
    let enc_pct = state
        .export_progress
        .as_ref()
        .map(|p| p.load(std::sync::atomic::Ordering::Acquire).min(100));
    let label = if enabled {
        if medal {
            tr_ui("Compress").to_owned()
        } else {
            tr_ui(&last_preset.short_label(custom_cap_mb)).to_owned()
        }
    } else {
        format!("{} {}%", tr_ui("Encoding"), enc_pct.unwrap_or(0))
    };
    let fg = if enabled { text_primary() } else { Color32::WHITE };
    let fill = if enabled {
        if medal {
            Color32::from_rgb(28, 28, 32)
        } else {
            Color32::TRANSPARENT
        }
    } else {
        Color32::from_rgba_unmultiplied(ac.r(), ac.g(), ac.b(), 36)
    };
    let icon_col = if enabled {
        if medal { text_primary() } else { ac }
    } else {
        Color32::WHITE
    };
    let text_w = ui
        .painter()
        .layout_no_wrap(label.clone(), FontId::proportional(12.0), fg)
        .size()
        .x;
    let main_w = (13.0 + 7.0 + text_w + 22.0).max(96.0);
    let arrow_w = 24.0;
    let morph_t = ui.ctx().animate_bool_with_time(
        Id::new(("export_btn_morph", clip.id)),
        !enabled,
        0.18,
    );
    let prog_t = ui.ctx().animate_value_with_time(
        Id::new(("export_btn_prog", clip.id)),
        enc_pct.map(|p| p as f32 / 100.0).unwrap_or(0.0),
        0.14,
    );
    let (rect, _) = ui.allocate_exact_size(Vec2::new(main_w + arrow_w, 34.0), Sense::hover());
    let arrow_rect = Rect::from_min_max(
        Pos2::new(rect.right() - arrow_w, rect.top()),
        rect.max,
    );
    let main_rect = Rect::from_min_max(rect.min, Pos2::new(arrow_rect.left(), rect.bottom()));
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let main_resp = ui.interact(main_rect, Id::new(("export_pill_main", clip.id)), sense);
    let arrow_resp = ui.interact(arrow_rect, Id::new(("export_pill_arrow", clip.id)), sense);

    if morph_t > 0.05 || !enabled {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(60));
        ui.painter().rect_filled(rect, Rounding::same(8.0), fill);
        let fill_w = rect.width() * prog_t.clamp(0.04, 1.0);
        let prog_r = Rect::from_min_max(rect.min, Pos2::new(rect.left() + fill_w, rect.bottom()));
        ui.painter()
            .with_clip_rect(prog_r)
            .rect_filled(rect, Rounding::same(8.0), ac);
        ui.painter()
            .rect_stroke(rect, Rounding::same(8.0), Stroke::new(1.0_f32, ac));
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            &label,
            FontId::proportional(12.0),
            fg,
        );
    } else {
        let main_fill = if enabled && main_resp.hovered() {
            if medal {
                card_hover()
            } else {
                Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 18)
            }
        } else {
            fill
        };
        let arrow_fill = if enabled && arrow_resp.hovered() {
            if medal {
                card_hover()
            } else {
                Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 18)
            }
        } else {
            fill
        };
        ui.painter().rect_filled(
            main_rect,
            Rounding {
                nw: 8.0,
                sw: 8.0,
                ne: 0.0,
                se: 0.0,
            },
            main_fill,
        );
        ui.painter().rect_filled(
            arrow_rect,
            Rounding {
                nw: 0.0,
                sw: 0.0,
                ne: 8.0,
                se: 8.0,
            },
            arrow_fill,
        );
        ui.painter().line_segment(
            [
                Pos2::new(arrow_rect.left(), arrow_rect.top() + 7.0),
                Pos2::new(arrow_rect.left(), arrow_rect.bottom() - 7.0),
            ],
            Stroke::new(1.0_f32, if medal { Color32::from_rgb(46, 46, 52) } else { border_col() }),
        );
        if medal {
            ui.painter().rect_stroke(
                rect,
                Rounding::same(8.0),
                Stroke::new(1.0_f32, Color32::from_rgb(46, 46, 52)),
            );
        }
        let ic_rect = Rect::from_center_size(
            Pos2::new(main_rect.left() + 16.5, rect.center().y),
            Vec2::splat(13.0),
        );
        paint_icon(ui.painter(), ic_rect, UiIcon::Codec, icon_col);
        ui.painter().text(
            Pos2::new(ic_rect.right() + 7.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            &label,
            FontId::proportional(12.0),
            fg,
        );
        paint_icon(
            ui.painter(),
            Rect::from_center_size(arrow_rect.center(), Vec2::splat(12.0)),
            UiIcon::ChevronDown,
            if enabled { text_muted() } else { contrasting_fg(ac) },
        );
    }

    let seg_dur = trim_range
        .map(|(s, e)| (e - s).max(0.0))
        .unwrap_or(clip.duration_secs);
    if let Some(tip) = export_long_clip_warning(clip, seg_dur, last_preset) {
        main_resp.clone().on_hover_text(tip);
    } else {
        main_resp.clone().on_hover_text(tr_ui("Runs the last used export preset"));
    }

    if main_resp.clicked() {
        state.start_last_export(clip, trim_range, now_secs);
        return;
    }
    if arrow_resp.clicked() {
        state.export_preset_menu_clip = if state.export_preset_menu_clip == Some(clip.id) {
            None
        } else {
            Some(clip.id)
        };
    }
    if state.export_preset_menu_clip != Some(clip.id) {
        return;
    }

    let mut chosen: Option<rewind::transcoder::ExportPreset> = None;
    let mut new_cap: Option<u32> = None;
    let lower_fp = clip.file_path.to_ascii_lowercase();
    let is_lossless_ok = lower_fp.ends_with(".mp4") || lower_fp.ends_with(".mkv");
    let area = egui::Area::new(Id::new(("export_preset_menu", clip.id)))
        .order(Order::Tooltip)
        .pivot(egui::Align2::LEFT_BOTTOM)
        .fixed_pos(rect.left_top() - Vec2::new(0.0, 6.0))
        .constrain(true)
        .show(ui.ctx(), |ui| {
            egui::Frame::none()
                .fill(popover_bg())
                .stroke(Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(255, 255, 255, 24),
                ))
                .rounding(Rounding::same(10.0))
                .inner_margin(Margin::same(10.0))
                .shadow(Shadow {
                    offset: Vec2::new(0.0, 12.0),
                    blur: 30.0,
                    spread: 2.0,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, 150),
                })
                .show(ui, |ui| {
                    ui.set_min_width(312.0);
                    popover_section_title(ui, "Export preset");
                    for kind in rewind::transcoder::ExportPresetKind::ALL {
                        let preset =
                            rewind::transcoder::preset_for_kind(kind, custom_cap_mb);
                        let mut preview = export_preview_text(preset, clip, seg_dur);
                        let row_enabled = kind
                            != rewind::transcoder::ExportPresetKind::OriginalQuality
                            || is_lossless_ok;
                        if kind == rewind::transcoder::ExportPresetKind::OriginalQuality
                            && !is_lossless_ok
                        {
                            preview = tr_ui("MP4 / MKV clips only").to_owned();
                        }
                        if popover_check_item_enabled(
                            ui,
                            kind.label(),
                            Some(&preview),
                            last_preset.kind == kind,
                            accent,
                            row_enabled,
                        ) {
                            chosen = Some(preset);
                        }
                        if kind == rewind::transcoder::ExportPresetKind::CustomSizeCap {
                            ui.horizontal(|ui| {
                                ui.add_space(10.0);
                                ui.spacing_mut().item_spacing.x = 6.0;
                                for mb in [10_u32, 25, 50, 100] {
                                    if export_cap_chip(
                                        ui,
                                        &format!("{mb} MB"),
                                        mb == custom_cap_mb,
                                        accent,
                                    ) {
                                        new_cap = Some(mb);
                                    }
                                }
                            });
                            ui.add_space(4.0);
                        }
                    }
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(tr_ui("Exports are saved to %APPDATA%\\Rewind\\exports and copied to the clipboard."))
                            .size(10.0)
                            .color(text_dim()),
                    );
                });
        });
    let pop_rect = area.response.rect;
    if ui.ctx().input(|i| i.pointer.any_click()) {
        if let Some(pos) = ui.ctx().pointer_interact_pos() {
            if !pop_rect.contains(pos) && !rect.contains(pos) {
                state.export_preset_menu_clip = None;
            }
        }
    }
    if let Some(cap) = new_cap {
        // Chips only change the cap; the Custom row starts the export.
        state.snapshot.config.custom_export_cap_mb = cap;
        state.push_config_update(now_secs);
    }
    if let Some(preset) = chosen {
        state.export_preset_menu_clip = None;
        if preset.kind == rewind::transcoder::ExportPresetKind::Discord {
            state.start_discord_encode(clip, trim_range, now_secs);
        } else {
            state.start_export(clip, preset, trim_range, now_secs);
        }
    }
}

fn render_medal_clip_modal_header(
    ui: &mut Ui,
    state: &mut RewindUiState,
    clip: &ClipRecord,
    now_unix: i64,
    now_secs: f64,
    ac: Color32,
    should_close: &mut bool,
) {
    let full = ui.max_rect();
    let right_w = 112.0_f32;
    let left_w = (full.width() - right_w).max(120.0);
    let left_r = Rect::from_min_size(full.left_top(), Vec2::new(left_w, full.height()));
    let mut l_ui = ui.new_child(egui::UiBuilder::new().max_rect(left_r));
    l_ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.add_space((full.height() - 35.0).max(0.0) * 0.5);
        if state.rename_editing {
            let resp = ui.add(
                TextEdit::singleline(&mut state.rename_buf)
                    .desired_width(300.0)
                    .font(FontId::proportional(15.0)),
            );
            if state.editor_rename_just_opened {
                resp.request_focus();
                state.editor_rename_just_opened = false;
            }
            let enter = ui.input(|i| i.key_pressed(Key::Enter));
            let esc = ui.input(|i| i.key_pressed(Key::Escape));
            if esc {
                state.rename_editing = false;
            } else if enter || resp.lost_focus() {
                state.rename_editing = false;
                if !state.rename_buf.trim().is_empty() {
                    let new_name = state.rename_buf.trim().to_owned();
                    state.dispatch_ipc(
                        IpcRequest::RenameClip {
                            id: clip.id,
                            title: new_name,
                        },
                        now_secs,
                    );
                }
            }
        } else {
            let disp_title = friendly_clip_title(&clip.title, &clip.game);
            let galley = ui.painter().layout_no_wrap(
                disp_title,
                FontId::proportional(15.5),
                text_primary(),
            );
            let pad_x = 6.0;
            let pen_w = 13.0;
            let gap = 6.0;
            let total_w = (galley.size().x + pad_x * 2.0 + gap + pen_w)
                .min((left_w - 8.0).max(40.0));
            let (t_rect, title_resp) =
                ui.allocate_exact_size(Vec2::new(total_w, 19.0), Sense::click());
            let hov = title_resp.hovered();
            if hov {
                ui.painter().rect_filled(t_rect, Rounding::same(6.0), pill_bg());
            }
            ui.painter().galley(
                Pos2::new(
                    t_rect.left() + pad_x,
                    t_rect.center().y - galley.size().y * 0.5,
                ),
                galley,
                text_primary(),
            );
            let pen_rect = Rect::from_center_size(
                Pos2::new(t_rect.right() - pad_x - pen_w * 0.5, t_rect.center().y),
                Vec2::splat(pen_w),
            );
            paint_icon(
                ui.painter(),
                pen_rect,
                UiIcon::Edit,
                if hov { text_primary() } else { text_dim() },
            );
            if title_resp
                .on_hover_text(tr_ui("Click to rename"))
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                state.rename_buf = clip.title.clone();
                state.rename_editing = true;
                state.editor_rename_just_opened = true;
            }
        }
        let res_fps = if clip.fps > 0 {
            format!("{} {}fps", clip.resolution_badge(), clip.fps)
        } else {
            clip.resolution_badge()
        };
        let meta = format!(
            "{} • {} • {} • {}",
            clip.game,
            clip.relative_time(now_unix),
            res_fps,
            format_file_size(clip.size_bytes)
        );
        let (row_r, _) =
            ui.allocate_exact_size(Vec2::new((left_w - 2.0).max(40.0), 15.0), Sense::hover());
        let ic_r = Rect::from_center_size(
            Pos2::new(row_r.left() + 6.5, row_r.center().y),
            Vec2::splat(13.0),
        );
        paint_game_badge(ui, state, ic_r, &clip.game, ac);
        ui.painter().text(
            Pos2::new(ic_r.right() + 6.0, row_r.center().y),
            egui::Align2::LEFT_CENTER,
            meta,
            FontId::proportional(11.5),
            text_muted(),
        );
    });
    let right_r =
        Rect::from_min_max(Pos2::new(full.right() - right_w, full.top()), full.right_bottom());
    let mut r_ui = ui.new_child(egui::UiBuilder::new().max_rect(right_r));
    r_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (cr, cresp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
        if cresp.hovered() {
            ui.painter().rect_filled(cr, Rounding::same(8.0), card_hover());
        }
        paint_icon(
            ui.painter(),
            cr.shrink(8.0),
            UiIcon::Close,
            if cresp.hovered() { text_primary() } else { text_muted() },
        );
        if cresp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            *should_close = true;
        }
        let (fr, fresp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
        if fresp.hovered() {
            ui.painter().rect_filled(fr, Rounding::same(8.0), card_hover());
        }
        paint_icon(
            ui.painter(),
            fr.shrink(7.0),
            UiIcon::Folder,
            if fresp.hovered() { text_primary() } else { text_muted() },
        );
        if fresp
            .on_hover_text(tr_ui("Show folder location"))
            .on_hover_cursor(CursorIcon::PointingHand)
            .clicked()
        {
            reveal_clip_with_toast(state, &clip.file_path, now_secs);
        }
        let (sr, sresp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
        if sresp.hovered() {
            ui.painter().rect_filled(sr, Rounding::same(8.0), card_hover());
        }
        let scol = if clip.favorite {
            STAR_GOLD
        } else if sresp.hovered() {
            text_primary()
        } else {
            text_muted()
        };
        paint_icon(
            ui.painter(),
            sr.shrink(7.0),
            if clip.favorite {
                UiIcon::StarFilled
            } else {
                UiIcon::StarOutline
            },
            scol,
        );
        if sresp
            .on_hover_cursor(CursorIcon::PointingHand)
            .clicked()
        {
            state.dispatch_ipc(IpcRequest::ToggleFavorite { id: clip.id }, now_secs);
        }
    });
}

fn ed_neutral(medal_col: Color32, _other: Color32) -> Color32 {
    medal_col
}

fn modal_action_pill(
    ui: &mut Ui,
    icon: UiIcon,
    label: &str,
    fg: Color32,
    fill: Color32,
    stroke: Color32,
    icon_col: Color32,
) -> bool {
    modal_action_pill_ex(ui, icon, label, fg, fill, stroke, icon_col, true, None)
}

#[allow(clippy::too_many_arguments)]
fn modal_action_pill_ex(
    ui: &mut Ui,
    icon: UiIcon,
    label: &str,
    fg: Color32,
    fill: Color32,
    stroke: Color32,
    icon_col: Color32,
    enabled: bool,
    tooltip: Option<&str>,
) -> bool {
    modal_action_pill_sized(
        ui,
        icon,
        label,
        fg,
        fill,
        stroke,
        icon_col,
        enabled,
        tooltip,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn modal_action_pill_sized(
    ui: &mut Ui,
    icon: UiIcon,
    label: &str,
    fg: Color32,
    fill: Color32,
    stroke: Color32,
    icon_col: Color32,
    enabled: bool,
    tooltip: Option<&str>,
    fixed_w: Option<f32>,
) -> bool {
    let label = tr_ui(label);
    let tooltip = tooltip.map(tr_ui);
    let text_w = ui.painter().layout_no_wrap(label.to_owned(), FontId::proportional(12.0), fg).size().x;
    let w = fixed_w.unwrap_or_else(|| (12.0 + 13.0 + 7.0 + text_w + 14.0).max(86.0));
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), sense);
    let draw_fill = if enabled && resp.hovered() {
        if fill == Color32::TRANSPARENT {
            Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 20)
        } else if fill == pill_bg() {
            card_hover()
        } else {
            fill
        }
    } else {
        fill
    };
    let content_left = rect.center().x - (13.0 + 7.0 + text_w) * 0.5;
    let ic_rect = Rect::from_center_size(
        Pos2::new(content_left + 6.5, rect.center().y),
        Vec2::splat(13.0),
    );
    let draw_pill = |painter: &egui::Painter, p_fill: Color32, p_stroke: Color32, p_fg: Color32, p_ic: Color32| {
        let p_rect = rect;
        painter.rect_filled(p_rect, Rounding::same(8.0), p_fill);
        if p_stroke.a() > 0 {
            painter.rect_stroke(p_rect, Rounding::same(8.0), Stroke::new(1.0_f32, p_stroke));
        }
        paint_icon(painter, ic_rect, icon, p_ic);
        painter.text(
            Pos2::new(ic_rect.right() + 7.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            FontId::proportional(12.0),
            p_fg,
        );
    };
    if let Some((origin, radius, old_ac, new_ac)) = THEME_SWEEP.with(|c| c.get()) {
        let (p_old_fill, p_new_fill, p_old_st, p_new_st, p_old_fg, p_new_fg) = if fill == new_ac {
            let old_fg = contrasting_fg(old_ac);
            let new_fg = contrasting_fg(new_ac);
            (old_ac, new_ac, old_ac, new_ac, old_fg, new_fg)
        } else if fill == pill_bg() {
            (
                draw_fill,
                if enabled && resp.hovered() { ui_pal_new().card_hover } else { ui_pal_new().pill_bg },
                stroke,
                if stroke.a() > 0 { ui_pal_new().border } else { stroke },
                fg,
                fg,
            )
        } else {
            (draw_fill, draw_fill, stroke, stroke, fg, fg)
        };
        if p_old_fill != p_new_fill {
            let p_old_ic = if fill == new_ac { p_old_fg } else { icon_col };
            let p_new_ic = if fill == new_ac { p_new_fg } else { icon_col };
            let p = ui.painter().with_clip_rect(rect);
            for s in build_swept_panel_shapes(rect, p_old_fill, p_new_fill, 8.0) {
                p.add(s);
            }
            if p_old_st.a() > 0 || p_new_st.a() > 0 {
                let st_col = if p_old_st == p_new_st {
                    p_old_st
                } else {
                    let dist = rect.center().distance(origin);
                    let blend = ((radius - dist) * 0.5).clamp(0.0, 1.0);
                    lerp_color(p_old_st, p_new_st, blend)
                };
                if st_col.a() > 0 {
                    ui.painter().rect_stroke(rect, Rounding::same(8.0), Stroke::new(1.0_f32, st_col));
                }
            }
            let ic_col = if p_old_ic == p_new_ic {
                p_old_ic
            } else {
                let dist = ic_rect.center().distance(origin);
                let blend = ((radius - dist) * 0.5).clamp(0.0, 1.0);
                lerp_color(p_old_ic, p_new_ic, blend)
            };
            let fg_col = if p_old_fg == p_new_fg {
                p_old_fg
            } else {
                let dist = rect.center().distance(origin);
                let blend = ((radius - dist) * 0.5).clamp(0.0, 1.0);
                lerp_color(p_old_fg, p_new_fg, blend)
            };
            paint_icon(ui.painter(), ic_rect, icon, ic_col);
            ui.painter().text(
                Pos2::new(ic_rect.right() + 7.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                FontId::proportional(12.0),
                fg_col,
            );
        } else {
            draw_pill(ui.painter(), draw_fill, stroke, fg, icon_col);
        }
    } else {
        draw_pill(ui.painter(), draw_fill, stroke, fg, icon_col);
    }
    let resp = if let Some(tip) = tooltip {
        resp.on_hover_text(tip)
    } else {
        resp
    };
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
    } else {
        false
    }
}

fn delete_clip_from_modal(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    clip_id: i64,
    next_clip_id: Option<i64>,
    prev_clip_id: Option<i64>,
    now_secs: f64,
) {
    state.dispatch_ipc(IpcRequest::DeleteClip { id: clip_id }, now_secs);
    let target_id = next_clip_id.or(prev_clip_id);
    if let Some(target) = target_id
        .and_then(|tid| state.snapshot.clips.iter().find(|c| c.id == tid).cloned())
    {
        let keep_fs = state.modal_fullscreen;
        state.open_clip_modal_with_ctx(ctx, &target, now_secs);
        state.modal_fullscreen = keep_fs;
    } else {
        state.close_clip_modal();
    }
}

fn try_nav_clip_id(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    target_id: i64,
    now_secs: f64,
    has_unsaved_edits: bool,
) -> bool {
    if state.edit_discard_prompt_open || state.trim_replace_confirm.is_some() {
        return false;
    }
    if has_unsaved_edits {
        state.edit_discard_prompt_open = true;
        return false;
    }
    let Some(target) = state
        .snapshot
        .clips
        .iter()
        .find(|c| c.id == target_id)
        .cloned()
    else {
        return false;
    };
    let keep_fs = state.modal_fullscreen;
    ctx.data_mut(|d| d.remove::<Rect>(Id::new("medal_modal_origin_rect")));
    state.open_clip_modal_with_ctx(ctx, &target, now_secs);
    state.modal_fullscreen = keep_fs;
    true
}

#[allow(clippy::too_many_arguments)]
fn nav_chevron_button_at(
    ui: &mut Ui,
    id: &str,
    rect: Rect,
    is_next: bool,
    tip: &str,
    enabled: bool,
    alpha: f32,
    screen: Rect,
) -> bool {
    let resp = ui.interact(
        rect,
        Id::new(id),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let hov = ui.ctx().animate_bool_with_time(
        Id::new((id, "hov")),
        enabled && resp.hovered(),
        0.12,
    );
    let ease = 1.0 - (1.0 - hov) * (1.0 - hov);
    let glyph_alpha = if enabled {
        (0.80 + 0.20 * ease) * alpha
    } else {
        0.30 * alpha
    };
    let col = Color32::from_rgba_unmultiplied(
        242,
        242,
        244,
        (glyph_alpha * 255.0).clamp(0.0, 255.0) as u8,
    );
    let c = rect.center();
    let pts = if is_next {
        vec![
            Pos2::new(c.x - 6.0, c.y - 11.0),
            Pos2::new(c.x + 6.0, c.y),
            Pos2::new(c.x - 6.0, c.y + 11.0),
        ]
    } else {
        vec![
            Pos2::new(c.x + 6.0, c.y - 11.0),
            Pos2::new(c.x - 6.0, c.y),
            Pos2::new(c.x + 6.0, c.y + 11.0),
        ]
    };
    ui.painter()
        .add(egui::Shape::line(pts, Stroke::new(2.0_f32, col)));
    if enabled && resp.hovered() && alpha > 0.05 {
        let layer = ui
            .ctx()
            .layer_painter(egui::LayerId::new(Order::Tooltip, Id::new("nav_arrow_tip")));
        let galley = ui.fonts(|f| {
            f.layout_no_wrap(
                tip.to_owned(),
                egui::FontId::proportional(12.5),
                Color32::WHITE,
            )
        });
        let tip_w = galley.size().x + 24.0;
        let tip_h = galley.size().y + 12.0;
        let tip_bottom = c.y - 11.0 - 12.0;
        let max_tip_left = (screen.right() - 8.0 - tip_w).max(screen.left() + 8.0);
        let tip_left = if is_next {
            (screen.right() - 8.0 - tip_w).clamp(screen.left() + 8.0, max_tip_left)
        } else {
            (screen.left() + 8.0).clamp(screen.left() + 8.0, max_tip_left)
        };
        let tip_top = (tip_bottom - tip_h).max(screen.top() + 8.0);
        let tip_rect = Rect::from_min_size(Pos2::new(tip_left, tip_top), Vec2::new(tip_w, tip_h));
        layer.rect_filled(
            tip_rect,
            Rounding::same(8.0),
            Color32::from_rgba_unmultiplied(22, 22, 24, (235.0 * alpha).clamp(0.0, 255.0) as u8),
        );
        layer.galley(
            Pos2::new(tip_rect.left() + 12.0, tip_rect.top() + 6.0),
            galley,
            Color32::from_rgba_unmultiplied(255, 255, 255, (255.0 * alpha).clamp(0.0, 255.0) as u8),
        );
    }
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
    } else {
        false
    }
}

fn render_undo_or_status_toast(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    now_secs: f64,
    modal_blocking: bool,
) {
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let undo_id = state.snapshot.pending_undo_clip_id;
    let bulk_bar_active = state.should_show_bulk_action_bar(modal_blocking);
    let active_y_target = if bulk_bar_active { -74.0_f32 } else { -22.0_f32 };
    let enc_pct = state
        .export_progress
        .as_ref()
        .map(|p| p.load(std::sync::atomic::Ordering::Acquire).min(100));

    let (msg_opt, banner_age) = if let Some(pct) = enc_pct {
        ctx.request_repaint_after(std::time::Duration::from_millis(80));
        let label = state
            .export_active_kind
            .map(|k| tr_ui(k.label()))
            .unwrap_or("clip");
        (Some(format!("Exporting {label}... {pct}%")), None)
    } else if let Some((msg, t)) = &state.status_banner {
        let age = (now_secs - *t).max(0.0) as f32;
        (Some(msg.clone()), Some(age))
    } else if undo_id.is_some() {
        (Some(tr_ui("Clip moved to trash").to_owned()), None)
    } else {
        (None, None)
    };

    let spring_id = Id::new("status_toast_spring");
    let Some(msg) = msg_opt else {
        ctx.data_mut(|d| d.insert_temp(spring_id, (48.0_f32, 0.0_f32)));
        return;
    };

    let (y_offset, alpha) = if let Some(age) = banner_age {
        let exit_start = 3.5_f32;
        let exiting = undo_id.is_none() && age >= exit_start;
        let y_target = if exiting { 52.0_f32 } else { active_y_target };
        let (stiffness, damping) = if exiting {
            (240.0_f32, 28.0_f32)
        } else {
            (320.0_f32, 22.0_f32)
        };
        let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.033);
        let (mut y_pos, mut y_vel) =
            ctx.data_mut(|d| d.get_temp::<(f32, f32)>(spring_id).unwrap_or((48.0, 0.0)));
        let accel = stiffness * (y_target - y_pos) - damping * y_vel;
        y_vel += accel * dt;
        y_pos += y_vel * dt;
        if exiting && y_pos >= 44.0 {
            state.status_banner = None;
            ctx.data_mut(|d| d.insert_temp(spring_id, (48.0_f32, 0.0_f32)));
            return;
        }
        ctx.data_mut(|d| d.insert_temp(spring_id, (y_pos, y_vel)));
        let settled = !exiting && (y_pos - y_target).abs() < 0.15 && y_vel.abs() < 1.0;
        if settled {
            if undo_id.is_none() {
                ctx.request_repaint_after(std::time::Duration::from_secs_f32(
                    (exit_start - age).max(0.008),
                ));
            }
        } else {
            ctx.request_repaint();
        }
        (y_pos, 1.0_f32)
    } else {
        let toast_t = anim_open_progress(
            ctx,
            Id::new("status_toast_anim"),
            if enc_pct.is_some() { 1 } else { 2 },
            now_secs,
            0.22,
        );
        let y_pos = active_y_target + (1.0 - toast_t) * 28.0;
        ctx.data_mut(|d| d.insert_temp(spring_id, (y_pos, 0.0_f32)));
        (y_pos, toast_t)
    };

    egui::Area::new(Id::new("status_toast"))
        .order(Order::Tooltip)
        .constrain(false)
        .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, y_offset))
        .show(ctx, |ui| {
            ui.set_opacity(alpha.clamp(0.0, 1.0));
            let toast_bg_idx = ui.painter().add(Shape::Noop);
            let toast_ac = sweep_color(
                Pos2::new(ctx.screen_rect().center().x, ctx.screen_rect().bottom() + y_offset - 18.0),
                accent.color(),
            );
            let toast_frame = egui::Frame::none()
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::new(1.0_f32, toast_ac))
                .rounding(Rounding::same(8.0))
                .inner_margin(Margin::symmetric(14.0, 8.0))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(msg).size(12.0).color(text_primary()));
                            if enc_pct.is_some() {
                                ui.add_space(10.0);
                                let cancel_btn = ui.add(
                                    egui::Button::new(
                                        RichText::new(tr_ui("Cancel")).size(12.0).color(toast_ac),
                                    )
                                    .frame(false),
                                );
                                if cancel_btn
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    state.cancel_export(now_secs);
                                }
                            } else if let Some(id) = undo_id {
                                ui.add_space(10.0);
                                if ui
                                    .button(RichText::new(tr_ui("Undo")).size(12.0).color(toast_ac))
                                    .clicked()
                                {
                                    state.dispatch_ipc(IpcRequest::UndoDelete { id }, now_secs);
                                }
                            }
                        });
                        if let Some(pct) = enc_pct {
                            ui.add_space(5.0);
                            let (bar_r, _) =
                                ui.allocate_exact_size(Vec2::new(250.0, 4.0), Sense::hover());
                            ui.painter().rect_filled(bar_r, Rounding::same(2.0), pill_bg());
                            let fill_w = (bar_r.width() * (pct as f32 / 100.0)).max(4.0);
                            let fill_r =
                                Rect::from_min_size(bar_r.left_top(), Vec2::new(fill_w, 4.0));
                            ui.painter()
                                .rect_filled(fill_r, Rounding::same(2.0), toast_ac);
                        }
                    });
                });
            let tf_rect = toast_frame.response.rect;
            let tf_shapes =
                build_swept_panel_shapes(tf_rect, popover_bg(), ui_pal_new().popover_bg, 8.0);
            ui.painter()
                .with_clip_rect(tf_rect)
                .set(toast_bg_idx, Shape::Vec(tf_shapes));
        });
}

fn render_encoder_capacity_alert(ctx: &egui::Context, state: &mut RewindUiState) {
    const ALERT_SECS: f32 = 6.5;
    let alert_id = Id::new("encoder_capacity_alert");
    let seen_id = Id::new("encoder_capacity_alert_seen");
    let hover_id = Id::new("encoder_capacity_alert_hover");
    let budget = state.snapshot.hardware.encode_budget_pixels_per_sec;
    let overloaded = budget > 0 && !state.snapshot.config.fits_encode_budget(budget);
    let signature = format!(
        "{}|{}|{}",
        state.snapshot.config.resolution.label(),
        state.snapshot.config.fps.compact_label(),
        state.snapshot.config.codec.short_name()
    );
    if !overloaded {
        ctx.data_mut(|d| {
            d.remove_temp::<(String, String, f32)>(alert_id);
            d.remove_temp::<String>(seen_id);
        });
        return;
    }
    let already_shown = ctx
        .data(|d| d.get_temp::<String>(seen_id))
        .as_deref()
        == Some(signature.as_str());
    if already_shown {
        ctx.data_mut(|d| d.remove_temp::<(String, String, f32)>(alert_id));
        return;
    }
    let (msg, mut remaining) = ctx.data_mut(|d| {
        if let Some((sig, msg, rem)) = d.get_temp::<(String, String, f32)>(alert_id) {
            if sig == signature {
                return (msg, rem);
            }
        }
        let msg = format!(
            "{} exceeds this GPU encoder's capacity; frames may drop",
            state.snapshot.config.top_bar_quality_label()
        );
        d.insert_temp(alert_id, (signature.clone(), msg.clone(), ALERT_SECS));
        (msg, ALERT_SECS)
    });
    if remaining <= 0.0 {
        ctx.data_mut(|d| {
            d.insert_temp(seen_id, signature);
            d.remove_temp::<(String, String, f32)>(alert_id);
        });
        return;
    }
    let dt = ctx.input(|i| i.stable_dt).clamp(0.0, 0.1);
    let paused = ctx.data(|d| d.get_temp::<bool>(hover_id)).unwrap_or(false);
    if !paused {
        remaining = (remaining - dt).max(0.0);
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(50));

    let fill = Color32::from_rgb(0x2a, 0x12, 0x15);
    let border = Color32::from_rgb(0x99, 0x1b, 0x1b);
    let text = Color32::from_rgb(0xfc, 0xa5, 0xa5);
    let area = egui::Area::new(Id::new("encoder_capacity_alert_area"))
        .order(Order::Foreground)
        .constrain(false)
        .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -66.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(fill)
                .stroke(Stroke::new(1.0_f32, border))
                .rounding(Rounding::same(8.0))
                .inner_margin(Margin::symmetric(14.0, 9.0))
                .show(ui, |ui| {
                    ui.label(RichText::new(msg.clone()).size(12.0).color(text));
                    ui.add_space(6.0);
                    let (bar, _) = ui.allocate_exact_size(Vec2::new(250.0, 3.0), Sense::hover());
                    ui.painter()
                        .rect_filled(bar, Rounding::same(2.0), Color32::from_rgb(0x3a, 0x18, 0x1b));
                    let frac = (remaining / ALERT_SECS).clamp(0.0, 1.0);
                    let fill_r = Rect::from_min_size(bar.left_top(), Vec2::new(bar.width() * frac, 3.0));
                    ui.painter().rect_filled(fill_r, Rounding::same(2.0), border);
                })
        });
    let hovered = area.response.hovered();
    ctx.data_mut(|d| d.insert_temp(hover_id, hovered));
    if !hovered {
        ctx.data_mut(|d| d.insert_temp(alert_id, (signature.clone(), msg, remaining)));
    }
    if remaining <= 0.0 {
        ctx.data_mut(|d| {
            d.insert_temp(seen_id, signature);
            d.remove_temp::<(String, String, f32)>(alert_id);
        });
    }
}

fn split_clip_pill(
    ui: &mut Ui,
    label: &str,
    keycap: &str,
    popup_open: bool,
    accent_color: Color32,
    flash_alpha: f32,
) -> (bool, bool, Rect) {
    let show_keycap = !keycap.trim().is_empty() && !keycap.eq_ignore_ascii_case("None");
    let kw = if show_keycap {
        let ktw = ui
            .painter()
            .layout_no_wrap(keycap.to_owned(), FontId::proportional(10.0), text_primary())
            .size()
            .x;
        (ktw + 12.0).max(24.0)
    } else {
        0.0
    };
    let ltw = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(12.0), text_primary())
        .size()
        .x;
    let main_w = if show_keycap {
        8.0 + kw + 7.0 + ltw + 10.0
    } else {
        11.0 + ltw + 11.0
    };
    let total_w = (main_w + 24.0).max(if show_keycap { 124.0 } else { 96.0 });
    let (rect, _) = ui.allocate_exact_size(Vec2::new(total_w, 28.0), Sense::hover());

    let main_r = Rect::from_min_max(rect.left_top(), Pos2::new(rect.right() - 24.0, rect.bottom()));
    let chev_r = Rect::from_min_max(Pos2::new(rect.right() - 24.0, rect.top()), rect.right_bottom());

    let main_resp = ui.interact(main_r, Id::new("split_save_btn"), Sense::click());
    let chev_resp = ui.interact(chev_r, Id::new("split_len_btn"), Sense::click());

    let hovered = popup_open || main_resp.hovered() || chev_resp.hovered();
    let base_bg = if hovered { card_hover() } else { pill_bg() };
    let new_pal = ui_pal_new();
    let new_base_bg = if hovered { new_pal.card_hover } else { new_pal.pill_bg };
    let base_border = if popup_open { border_bright() } else { border_col() };
    let bg = lerp_color(base_bg, accent_color, flash_alpha * 0.28);
    let new_bg = lerp_color(new_base_bg, accent_color, flash_alpha * 0.28);
    let border = lerp_color(base_border, accent_color, flash_alpha * 0.92);

    if flash_alpha > 0.01 {
        ui.painter().rect_stroke(
            rect.expand(1.5),
            Rounding::same(8.5),
            Stroke::new(
                2.0_f32,
                Color32::from_rgba_unmultiplied(
                    accent_color.r(),
                    accent_color.g(),
                    accent_color.b(),
                    (flash_alpha * 95.0) as u8,
                ),
            ),
        );
    }
    paint_swept_rounded_rect(ui.painter(), rect, 7.0, bg, new_bg, Stroke::new(1.0_f32, border));
    ui.painter().line_segment(
        [
            Pos2::new(chev_r.left(), rect.top() + 5.0),
            Pos2::new(chev_r.left(), rect.bottom() - 5.0),
        ],
        Stroke::new(1.0_f32, border_col()),
    );

    let label_x = if show_keycap {
        let k_rect = Rect::from_min_size(
            Pos2::new(rect.left() + 8.0, rect.center().y - 9.0),
            Vec2::new(kw, 18.0),
        );
        ui.painter()
            .rect_filled(k_rect, Rounding::same(4.0), Color32::from_rgb(36, 36, 40));
        ui.painter().rect_stroke(
            k_rect,
            Rounding::same(4.0),
            Stroke::new(1.0_f32, Color32::from_rgb(63, 63, 70)),
        );
        ui.painter().text(
            k_rect.center(),
            egui::Align2::CENTER_CENTER,
            keycap,
            FontId::proportional(10.0),
            text_primary(),
        );
        k_rect.right() + 7.0
    } else {
        rect.left() + 10.0
    };
    ui.painter().text(
        Pos2::new(label_x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.0),
        text_primary(),
    );

    paint_icon(
        ui.painter(),
        Rect::from_center_size(chev_r.center(), Vec2::splat(10.0)),
        UiIcon::ChevronDown,
        text_muted(),
    );

    (
        main_resp.on_hover_cursor(CursorIcon::PointingHand).clicked(),
        chev_resp.on_hover_cursor(CursorIcon::PointingHand).clicked(),
        rect,
    )
}

fn dropdown_pill(
    ui: &mut Ui,
    label: &str,
    dot_color: Option<Color32>,
    keycap: Option<&str>,
    active: bool,
    min_w: f32,
) -> Response {
    let label = tr_ui(label);
    let text_w = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(12.0), text_primary())
        .size()
        .x;
    let keycap_w = keycap
        .map(|k| {
            ui.painter()
                .layout_no_wrap(k.to_owned(), FontId::proportional(10.0), text_primary())
                .size()
                .x
                + 18.0
        })
        .unwrap_or(0.0);
    let dot_w = if dot_color.is_some() { 14.0 } else { 0.0 };
    let w = (text_w + keycap_w + dot_w + 34.0).max(min_w);

    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let pill_r = if is_medal_theme() { 7.0 } else { 8.0 };
    paint_swept_pill_box(ui.painter(), rect, pill_r, active || resp.hovered(), active || (!is_medal_theme() && resp.hovered()));

    let mut x = rect.left() + 10.0;
    if let Some(dot) = dot_color {
        ui.painter()
            .circle_filled(Pos2::new(x + 3.0, rect.center().y), 3.2, dot);
        x += 12.0;
    }

    ui.painter().text(
        Pos2::new(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        if is_medal_theme() { FontId::proportional(12.0) } else { ui_semibold(12.0) },
        text_primary(),
    );

    let chev_r =
        Rect::from_center_size(Pos2::new(rect.right() - 12.0, rect.center().y), Vec2::splat(10.0));
    paint_icon(ui.painter(), chev_r, UiIcon::ChevronDown, text_muted());

    resp.on_hover_cursor(CursorIcon::PointingHand)
}

fn icon_button(
    ui: &mut Ui,
    size: Vec2,
    icon: UiIcon,
    color: Color32,
    bg: Color32,
    enabled: bool,
) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let hov_t = ui.ctx().animate_bool_with_time(
        resp.id.with("icon_btn_hov"),
        enabled && resp.hovered(),
        0.12,
    );
    if bg != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, Rounding::same(6.0), bg);
    }
    if hov_t > 0.01 {
        let ch = card_hover();
        ui.painter().rect_filled(
            rect,
            Rounding::same(6.0),
            Color32::from_rgba_unmultiplied(ch.r(), ch.g(), ch.b(), ((ch.a() as f32) * hov_t) as u8),
        );
    }
    paint_icon(ui.painter(), rect.shrink(6.0), icon, color);
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

fn window_ctrl_button(ui: &mut Ui, icon: UiIcon, is_close: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(30.0, 28.0), Sense::click());
    if resp.hovered() {
        let hover_bg = if is_close && !is_medal_theme() {
            Color32::from_rgb(196, 43, 28)
        } else {
            card_hover()
        };
        ui.painter().rect_filled(rect, Rounding::same(5.0), hover_bg);
    }
    let fg = if resp.hovered() { text_primary() } else { text_muted() };
    paint_icon(ui.painter(), rect.shrink(7.0), icon, fg);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

fn paint_user_avatar(
    painter: &egui::Painter,
    rect: Rect,
    avatar_tex: Option<&egui::TextureHandle>,
    accent: Color32,
    active: bool,
) {
    let rad = rect.width().min(rect.height()) * 0.5 - 1.5;
    let c = rect.center();
    let av_ac = sweep_color(c, accent);
    let border = if active { border_bright() } else { border_col() };
    if let Some(tex) = avatar_tex {
        let img_rect = Rect::from_center_size(c, Vec2::splat(rad * 2.0));
        paint_rounded_image(
            painter,
            tex.id(),
            img_rect,
            Rounding::same(rad),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        let fill = if active {
            Color32::from_rgba_unmultiplied(av_ac.r(), av_ac.g(), av_ac.b(), 36)
        } else {
            icon_box_bg()
        };
        painter.circle_filled(c, rad, fill);
        let head_r = rad * 0.30;
        painter.circle_filled(c + Vec2::new(0.0, -rad * 0.20), head_r, av_ac);
        let body_rect = Rect::from_center_size(
            c + Vec2::new(0.0, rad * 0.42),
            Vec2::new(rad * 1.05, rad * 0.56),
        );
        painter.rect_filled(
            body_rect,
            Rounding {
                nw: rad * 0.45,
                ne: rad * 0.45,
                sw: rad * 0.25,
                se: rad * 0.25,
            },
            av_ac,
        );
    }
    painter.circle_stroke(c, rad, Stroke::new(1.0_f32, border));
}

fn encoder_load_badge(ui: &mut Ui, budget: u64, config: &AppConfig) {
    if budget == 0 || config.fits_encode_budget(budget) {
        return;
    }
    let load_lbl = tr_ui("High encoder load");
    let load_tw = ui
        .painter()
        .layout_no_wrap(load_lbl.to_owned(), FontId::proportional(11.0), Color32::from_rgb(232, 200, 138))
        .size()
        .x;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new((load_tw + 28.0).max(112.0), 20.0), Sense::hover());
    let amber = Color32::from_rgb(226, 178, 96);
    ui.painter().rect_filled(
        rect,
        Rounding::same(5.0),
        Color32::from_rgba_unmultiplied(217, 170, 90, 26),
    );
    ui.painter().rect_stroke(
        rect,
        Rounding::same(5.0),
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(217, 170, 90, 76)),
    );
    ui.painter()
        .circle_filled(Pos2::new(rect.left() + 11.0, rect.center().y), 2.6, amber);
    ui.painter().text(
        Pos2::new(rect.left() + 19.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        load_lbl,
        FontId::proportional(11.0),
        Color32::from_rgb(232, 200, 138),
    );
    resp.on_hover_text(tr_ui(
        "This mode is above your GPU encoder's measured capacity. Recording still runs; steps are taken automatically if frames are dropped.",
    ));
}

fn avatar_button(
    ui: &mut Ui,
    avatar_tex: Option<&egui::TextureHandle>,
    active: bool,
    accent: ThemeAccent,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    paint_user_avatar(
        ui.painter(),
        rect,
        avatar_tex,
        accent.color(),
        active || resp.hovered(),
    );
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

fn settings_section_header(ui: &mut Ui, title: &str, right_hint: Option<&str>) {
    if is_medal_theme() {
        return;
    }
    let title = tr_ui(title);
    let right_hint = right_hint.map(tr_ui);
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).font(ui_semibold(14.0)).color(text_primary()));
        if let Some(hint) = right_hint {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(hint).size(11.5).color(text_dim()));
            });
        }
    });
    ui.add_space(10.0);
}

fn settings_card(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    let medal = is_medal_theme();
    let old_bg = card_bg();
    let new_bg = ui_pal_new().card_bg;
    let bg_idx = ui.painter().add(Shape::Noop);
    let radius = if medal { 8.0 } else { 10.0 };
    let resp = egui::Frame::none()
        .fill(Color32::TRANSPARENT)
        .stroke(if medal {
            Stroke::NONE
        } else {
            Stroke::new(1.0_f32, border_col())
        })
        .rounding(Rounding::same(radius))
        .inner_margin(if medal {
            Margin {
                left: 24.0,
                right: 24.0,
                top: 20.0,
                bottom: 20.0,
            }
        } else {
            Margin::symmetric(18.0, 14.0)
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
    let card_rect = resp.response.rect;
    let shapes = build_swept_panel_shapes(card_rect, old_bg, new_bg, radius);
    ui.painter().with_clip_rect(card_rect).set(bg_idx, Shape::Vec(shapes));
}

fn settings_divider(ui: &mut Ui) {
    let pad = if is_medal_theme() { 12.0 } else { 8.0 };
    ui.add_space(pad);
    let (_, rect) = ui.allocate_space(Vec2::new(ui.available_width(), 1.0));
    ui.painter().line_segment(
        [rect.left_center(), rect.right_center()],
        Stroke::new(1.0_f32, divider_col()),
    );
    ui.add_space(pad);
}

fn settings_row(
    ui: &mut Ui,
    icon: UiIcon,
    icon_color: Color32,
    title: &str,
    subtitle: &str,
    right_ctrl: impl FnOnce(&mut Ui),
) {
    let title = tr_ui(title);
    let subtitle = tr_ui(subtitle);
    let medal_row = is_medal_theme();
    let row_h = if medal_row { 38.0 } else { 32.0 };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = if medal_row { 14.0 } else { 12.0 };
        let (icon_box, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
        if !medal_row {
            ui.painter()
                .rect_filled(icon_box, Rounding::same(8.0), icon_box_bg());
        }
        paint_icon(
            ui.painter(),
            icon_box.shrink(8.0),
            icon,
            if medal_row {
                icon_color
            } else {
                text_primary()
            },
        );

        let rw_id = Id::new(("settings_row_rw", title));
        let cached_rw = ui.ctx().data(|d| d.get_temp::<f32>(rw_id)).unwrap_or(160.0);
        let text_max_w = (ui.available_width() - cached_rw - 12.0).max(80.0);
        ui.allocate_ui_with_layout(
            Vec2::new(text_max_w, row_h),
            Layout::top_down(Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(
                    RichText::new(title)
                        .font(if medal_row {
                            FontId::proportional(14.0)
                        } else {
                            ui_semibold(13.5)
                        })
                        .color(text_primary()),
                );
                ui.label(
                    RichText::new(subtitle)
                        .size(if medal_row { 12.5 } else { 12.0 })
                        .color(text_muted()),
                );
            },
        );

        let mut measured_rw = 0.0_f32;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let inner = ui.scope(|ui| {
                right_ctrl(ui);
            });
            measured_rw = inner.response.rect.width().max(0.0);
        });
        if (measured_rw - cached_rw).abs() > 1.0 {
            ui.ctx().data_mut(|d| d.insert_temp(rw_id, measured_rw));
            ui.ctx().request_repaint();
        }
    });
}

fn volume_row(ui: &mut Ui, id_salt: &str, vol: &mut u32, accent: Color32) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.add_space(44.0);
        ui.label(RichText::new(tr_ui("Volume")).size(11.0).color(text_muted()));
        ui.add_space(8.0);
        let slider_w = (ui.available_width() - 48.0).max(120.0);
        ui.allocate_ui(Vec2::new(slider_w, 18.0), |ui| {
            let mut v = *vol as f32;
            if custom_slider(ui, id_salt, &mut v, 0.0, 100.0, accent) {
                *vol = v.round() as u32;
                changed = true;
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(format!("{}%", *vol)).size(12.0).color(text_primary()));
        });
    });
    changed
}

fn hotkey_row(
    ui: &mut Ui,
    title: &str,
    subtitle: &str,
    keycap: &str,
    rebinding: bool,
    accent: Color32,
    on_click: impl FnOnce(),
) {
    let title = tr_ui(title);
    let subtitle = tr_ui(subtitle);
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(title).font(ui_semibold(13.5)).color(text_primary()));
            ui.label(RichText::new(subtitle).size(12.0).color(text_muted()));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let is_disabled = keycap.trim().is_empty() || keycap.eq_ignore_ascii_case("None");
            let display_owned = if rebinding || is_disabled {
                String::new()
            } else {
                rewind::win_ffi::hotkey_display_label(keycap)
            };
            let label = if rebinding {
                tr_ui("Press key...")
            } else if is_disabled {
                tr_ui("None")
            } else {
                &display_owned
            };
            let key_tw = ui
                .painter()
                .layout_no_wrap(label.to_owned(), ui_semibold(12.0), text_primary())
                .size()
                .x;
            let (rect, resp) = ui.allocate_exact_size(Vec2::new((key_tw + 24.0).max(98.0), 30.0), Sense::click());
            let bg = if rebinding {
                Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 35)
            } else if resp.hovered() {
                card_hover()
            } else {
                pill_bg()
            };
            let border = if rebinding {
                accent
            } else {
                border_bright()
            };
            ui.painter().rect_filled(rect, Rounding::same(7.0), bg);
            ui.painter()
                .rect_stroke(rect, Rounding::same(7.0), Stroke::new(1.0_f32, border));
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                label,
                ui_semibold(12.0),
                if rebinding {
                    accent
                } else if is_disabled {
                    text_muted()
                } else {
                    text_primary()
                },
            );
            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                on_click();
            }
        });
    });
}

fn toggle_switch(ui: &mut Ui, id_salt: &str, on: &mut bool, accent: Color32) -> bool {
    ui.push_id(id_salt, |ui| {
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(38.0, 20.0), Sense::click());
        let anim_t = ui
            .ctx()
            .animate_bool_with_time(Id::new(("toggle_anim", id_salt)), *on, 0.14);
        let local_ac = sweep_color(rect.center(), accent);
        let off_track = if is_medal_theme() {
            Color32::from_rgb(0x4E, 0x4E, 0x4F)
        } else {
            track_bg()
        };
        let bg = lerp_color(off_track, local_ac, anim_t);
        ui.painter().rect_filled(rect, Rounding::same(10.0), bg);
        let x0 = rect.left() + 10.0;
        let x1 = rect.right() - 10.0;
        let knob_x = x0 + (x1 - x0) * anim_t;
        let knob_off = if is_medal_theme() {
            Color32::from_rgb(0xB3, 0xB3, 0xB3)
        } else {
            Color32::WHITE
        };
        let knob_col = lerp_color(knob_off, contrasting_fg(local_ac), anim_t);
        let squash = (anim_t * std::f32::consts::PI).sin();
        let knob_rx = 7.5 + squash * 3.8;
        let knob_ry = 7.5 - squash * 1.6;
        let knob_rect = Rect::from_center_size(
            Pos2::new(knob_x, rect.center().y),
            Vec2::new(knob_rx * 2.0, knob_ry * 2.0),
        );
        ui.painter()
            .rect_filled(knob_rect, Rounding::same(knob_ry), knob_col);
        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            *on = !*on;
            return true;
        }
        false
    })
    .inner
}

fn custom_slider(
    ui: &mut Ui,
    id_salt: &str,
    val: &mut f32,
    min: f32,
    max: f32,
    accent: Color32,
) -> bool {
    custom_slider_ex(ui, id_salt, val, min, max, accent, 2.0, 6.5)
}

#[allow(clippy::too_many_arguments)]
fn paint_timecode_pill(
    ctx: &egui::Context,
    id: Id,
    anchor: Pos2,
    secs: f32,
    active: bool,
) {
    let t = ctx.animate_bool_with_time(id, active, 0.10);
    if t <= 0.01 {
        return;
    }
    let s = secs.max(0.0);
    let total_tenths = (s * 10.0).round() as u32;
    let tenths = total_tenths % 10;
    let total_secs = total_tenths / 10;
    let mins = total_secs / 60;
    let rem_secs = total_secs % 60;
    let label = format!("{mins}:{rem_secs:02}.{tenths}");
    let painter = ctx.layer_painter(egui::LayerId::new(Order::Tooltip, id));
    let fg = Color32::from_rgba_unmultiplied(244, 244, 246, (255.0 * t) as u8);
    let galley = painter.layout_no_wrap(label, FontId::proportional(11.0), fg);
    let pw = (galley.size().x + 14.0).max(42.0);
    let ph = 22.0_f32;
    let cx = anchor.x.clamp(pw * 0.5 + 8.0, (ctx.screen_rect().right() - pw * 0.5 - 8.0).max(pw * 0.5 + 8.0));
    let cy = anchor.y - (5.0 + ph * 0.5) * t;
    let rect = Rect::from_center_size(Pos2::new(cx, cy), Vec2::new(pw, ph));
    let bg = Color32::from_rgba_unmultiplied(22, 22, 24, (244.0 * t) as u8);
    let stroke = Color32::from_rgba_unmultiplied(255, 255, 255, (34.0 * t) as u8);
    painter.rect_filled(rect, Rounding::same(6.0), bg);
    painter.rect_stroke(rect, Rounding::same(6.0), Stroke::new(1.0_f32, stroke));
    let tri = vec![
        Pos2::new(cx - 4.5, rect.bottom() - 0.5),
        Pos2::new(cx + 4.5, rect.bottom() - 0.5),
        Pos2::new(cx, rect.bottom() + 4.0),
    ];
    painter.add(egui::Shape::convex_polygon(tri, bg, Stroke::NONE));
    painter.galley(
        Pos2::new(rect.center().x - galley.size().x * 0.5, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
}

fn custom_slider_ex(
    ui: &mut Ui,
    id_salt: &str,
    val: &mut f32,
    min: f32,
    max: f32,
    accent: Color32,
    track_half_h: f32,
    thumb_base_r: f32,
) -> bool {
    ui.push_id(id_salt, |ui| {
        let w = ui.available_width().max(60.0);
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 18.0), Sense::click_and_drag());
        let track_r = Rect::from_min_max(
            Pos2::new(rect.left() + 6.0, rect.center().y - track_half_h),
            Pos2::new(rect.right() - 6.0, rect.center().y + track_half_h),
        );
        let mut changed = false;
        let span = (max - min).max(0.0001);
        let mut raw_frac = None;
        if resp.dragged() || resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let t = ((pos.x - track_r.left()) / track_r.width()).clamp(0.0, 1.0);
                *val = min + t * span;
                raw_frac = Some(t);
                changed = true;
            }
        }
        let target_frac = raw_frac.unwrap_or_else(|| ((*val - min) / span).clamp(0.0, 1.0));
        let anim_time = if resp.dragged() { 0.0 } else { 0.12 };
        let vis_frac = ui
            .ctx()
            .animate_value_with_time(Id::new(("slider_vis", id_salt)), target_frac, anim_time)
            .clamp(0.0, 1.0);
        let thumb_x = track_r.left() + vis_frac * track_r.width();
        let active_scale = ui.ctx().animate_bool_with_time(
            Id::new(("slider_hover", id_salt)),
            resp.hovered() || resp.dragged(),
            0.12,
        );
        let thumb_r = thumb_base_r + active_scale * 1.2;

        let local_ac = sweep_color(Pos2::new(thumb_x, rect.center().y), accent);
        ui.painter()
            .rect_filled(track_r, Rounding::same(track_half_h), track_bg());
        let active_r = Rect::from_min_max(track_r.left_top(), Pos2::new(thumb_x, track_r.bottom()));
        if let Some((origin, radius, old_ac, new_ac)) = THEME_SWEEP.with(|c| c.get()).filter(|(_, _, _, na)| *na == accent) {
            ui.painter()
                .rect_filled(active_r, Rounding::same(track_half_h), old_ac);
            let dy = (rect.center().y - origin.y).abs();
            if dy < radius {
                let dx = (radius * radius - dy * dy).sqrt();
                let ix0 = (origin.x - dx).max(active_r.left());
                let ix1 = (origin.x + dx).min(active_r.right());
                if ix1 > ix0 {
                    let clip_in = Rect::from_min_max(
                        Pos2::new(ix0, active_r.top() - 1.0),
                        Pos2::new(ix1, active_r.bottom() + 1.0),
                    );
                    ui.painter()
                        .with_clip_rect(clip_in)
                        .rect_filled(active_r, Rounding::same(track_half_h), new_ac);
                }
            }
        } else {
            ui.painter()
                .rect_filled(active_r, Rounding::same(track_half_h), local_ac);
        }

        if thumb_r > 0.5 {
            ui.painter()
                .circle_filled(Pos2::new(thumb_x, rect.center().y), thumb_r, Color32::WHITE);
            ui.painter().circle_stroke(
                Pos2::new(thumb_x, rect.center().y),
                thumb_r,
                Stroke::new((thumb_base_r * 0.34).max(1.4), local_ac),
            );
        }

        let _ = resp.clone().on_hover_cursor(CursorIcon::PointingHand);

        if thumb_base_r > 0.5 && id_salt != "player_scrub" && id_salt != "player_scrub_slider" {
            let vel_id = Id::new(("slider_vel", id_salt));
            let (prev_x, prev_tilt) = ui
                .ctx()
                .data(|d| d.get_temp::<(f32, f32)>(vel_id))
                .unwrap_or((thumb_x, 0.0));
            let dt = ui.input(|i| i.stable_dt).clamp(0.001, 0.05);
            let target_tilt = if resp.dragged() {
                let vx = (thumb_x - prev_x) / dt;
                (vx * 0.00045).clamp(-0.36, 0.36)
            } else {
                0.0
            };
            let lerp_k = if resp.dragged() { 0.35 } else { 0.22 };
            let tilt = prev_tilt + (target_tilt - prev_tilt) * lerp_k;
            ui.ctx().data_mut(|d| d.insert_temp(vel_id, (thumb_x, tilt)));
            if tilt.abs() > 0.004 {
                ui.ctx().request_repaint();
            }

            let tip_t = ui.ctx().animate_bool_with_time(
                Id::new(("slider_tip", id_salt)),
                resp.dragged(),
                0.12,
            );
            if tip_t > 0.01 {
                let label = if id_salt == "player_scrub_slider" {
                    format_m_ss(*val)
                } else if span <= 1.01 && max <= 1.01 && min >= 0.0 {
                    format!("{}%", (*val * 100.0).round() as i32)
                } else {
                    format!("{}", val.round() as i64)
                };
                let tip_painter = ui.ctx().layer_painter(egui::LayerId::new(
                    Order::Tooltip,
                    Id::new(("slider_tip_layer", id_salt)),
                ));
                let galley = tip_painter.layout_no_wrap(
                    label,
                    FontId::proportional(11.0),
                    Color32::from_rgba_unmultiplied(244, 244, 246, (255.0 * tip_t) as u8),
                );
                let pw = (galley.size().x + 14.0).max(28.0);
                let ph = 22.0_f32;
                let pivot = Pos2::new(thumb_x, rect.center().y - thumb_r - 4.0);
                let pill_cy = -(5.0 + ph * 0.5) * tip_t;
                let (sin_t, cos_t) = tilt.sin_cos();
                let rot = |ox: f32, oy: f32| -> Pos2 {
                    Pos2::new(
                        pivot.x + ox * cos_t - oy * sin_t,
                        pivot.y + ox * sin_t + oy * cos_t,
                    )
                };
                let bg_col = Color32::from_rgba_unmultiplied(22, 22, 24, (244.0 * tip_t) as u8);
                let stroke_col =
                    Color32::from_rgba_unmultiplied(255, 255, 255, (32.0 * tip_t) as u8);
                let hw = pw * 0.5;
                let hh = ph * 0.5;
                let r = 5.0_f32.min(hw).min(hh);
                let mut pts = Vec::with_capacity(20);
                let corners = [
                    (hw - r, pill_cy - hh + r, -std::f32::consts::FRAC_PI_2, 0.0),
                    (hw - r, pill_cy + hh - r, 0.0, std::f32::consts::FRAC_PI_2),
                    (-hw + r, pill_cy + hh - r, std::f32::consts::FRAC_PI_2, std::f32::consts::PI),
                    (-hw + r, pill_cy - hh + r, std::f32::consts::PI, std::f32::consts::PI * 1.5),
                ];
                for (cx, cy, a0, a1) in corners {
                    for s in 0..=3 {
                        let a = a0 + (a1 - a0) * (s as f32 / 3.0);
                        pts.push(rot(cx + a.cos() * r, cy + a.sin() * r));
                    }
                }
                tip_painter.add(egui::Shape::convex_polygon(
                    pts,
                    bg_col,
                    Stroke::new(1.0_f32, stroke_col),
                ));
                let tri = vec![
                    rot(-4.5, pill_cy + hh - 0.5),
                    rot(4.5, pill_cy + hh - 0.5),
                    rot(0.0, pill_cy + hh + 4.5),
                ];
                tip_painter.add(egui::Shape::convex_polygon(tri, bg_col, Stroke::NONE));
                let text_center = rot(0.0, pill_cy);
                let gx = galley.size().x * 0.5;
                let gy = galley.size().y * 0.5;
                let text_pos = Pos2::new(
                    text_center.x - gx * cos_t + gy * sin_t,
                    text_center.y - gx * sin_t - gy * cos_t,
                );
                let mut ts = egui::epaint::TextShape::new(
                    text_pos,
                    galley,
                    Color32::from_rgba_unmultiplied(244, 244, 246, (255.0 * tip_t) as u8),
                );
                ts.angle = tilt;
                tip_painter.add(ts);
            }
        }

        changed
    })
    .inner
}

fn popover_section_title(ui: &mut Ui, title: &str) {
    let title = tr_ui(title);
    ui.add_space(2.0);
    ui.label(RichText::new(title).size(10.0).strong().color(text_dim()));
    ui.add_space(4.0);
}

fn popover_settings_link_btn(ui: &mut Ui, label: &str, accent: ThemeAccent) -> bool {
    let label = tr_ui(label);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
    let bg = if resp.hovered() {
        accent.color()
    } else {
        accent.soft_bg()
    };
    let fg = if resp.hovered() {
        contrasting_fg(accent.color())
    } else {
        accent.color()
    };
    ui.painter().rect_filled(rect, Rounding::same(7.0), bg);
    ui.painter()
        .rect_stroke(rect, Rounding::same(7.0), Stroke::new(1.0_f32, accent.color()));
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(12.0),
        fg,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

#[allow(clippy::too_many_arguments)]
fn render_exe_list_block(
    ui: &mut Ui,
    title: &str,
    subtitle: &str,
    hint: &str,
    add_label: &str,
    input: &mut String,
    entries: &[String],
    accent: ThemeAccent,
    popup_kind: ActivePopup,
    active_popup: &mut ActivePopup,
    popup_anchor: &mut Option<Rect>,
    popup_toggled: &mut bool,
    running_apps_cache: &mut Vec<rewind::game_detector::RunningWindowApp>,
    add_out: &mut Option<String>,
    remove_out: &mut Option<usize>,
) -> bool {
    let hint = tr_ui(hint);
    let add_label = tr_ui(add_label);
    let mut interacted = false;
    settings_row(ui, UiIcon::Monitor, accent.color(), title, subtitle, |ui| {
        if !entries.is_empty() {
            ui.label(
                RichText::new(format!("{}", entries.len()))
                    .size(11.0)
                    .strong()
                    .color(text_muted()),
            );
        }
    });

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(44.0);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let row_h = 28.0_f32;
            let mut enter_pressed = false;
            let frame_resp = egui::Frame::none()
                .fill(pill_bg())
                .stroke(Stroke::new(1.0_f32, border_col()))
                .rounding(Rounding::same(7.0))
                .inner_margin(Margin::symmetric(10.0, 5.0))
                .show(ui, |ui| {
                    ui.set_min_height(row_h - 10.0);
                    ui.set_max_height(row_h - 10.0);
                    let txt_resp = ui.add(
                        TextEdit::singleline(input)
                            .desired_width(188.0)
                            .frame(false)
                            .font(FontId::proportional(12.0))
                            .hint_text(hint),
                    );
                    enter_pressed =
                        txt_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                });

            let btn_h = frame_resp.response.rect.height().max(row_h);
            let add_fg = contrasting_fg(accent.color());
            let label_w = ui
                .painter()
                .layout_no_wrap(add_label.to_owned(), FontId::proportional(12.0), add_fg)
                .size()
                .x;
            let btn_w = (label_w + 42.0).max(78.0);
            let (btn_rect, btn_resp) =
                ui.allocate_exact_size(Vec2::new(btn_w, btn_h), Sense::click());
            let btn_bg = if btn_resp.hovered() {
                accent.color().lerp_to_gamma(Color32::WHITE, 0.12)
            } else {
                accent.color()
            };
            ui.painter()
                .rect_filled(btn_rect, Rounding::same(7.0), btn_bg);
            paint_icon(
                ui.painter(),
                Rect::from_center_size(
                    Pos2::new(btn_rect.left() + 16.0, btn_rect.center().y),
                    Vec2::splat(12.0),
                ),
                UiIcon::Check,
                add_fg,
            );
            ui.painter().text(
                Pos2::new(btn_rect.left() + 28.0, btn_rect.center().y),
                egui::Align2::LEFT_CENTER,
                add_label,
                FontId::proportional(12.0),
                add_fg,
            );
            let clicked = btn_resp.on_hover_cursor(CursorIcon::PointingHand).clicked();
            if (clicked || enter_pressed) && !input.trim().is_empty() {
                *add_out = Some(input.trim().to_owned());
                input.clear();
                interacted = true;
            }

            let resp = dropdown_pill(
                ui,
                "Running apps",
                None,
                None,
                *active_popup == popup_kind,
                132.0,
            );
            if resp.clicked() {
                *running_apps_cache = rewind::game_detector::enumerate_running_window_apps();
                *active_popup = if *active_popup == popup_kind {
                    ActivePopup::None
                } else {
                    popup_kind
                };
                *popup_toggled = true;
            }
            if *active_popup == popup_kind {
                *popup_anchor = Some(resp.rect);
            }

            let browse_lbl = tr_ui("Browse .exe...");
            let browse_text_w = ui
                .painter()
                .layout_no_wrap(
                    browse_lbl.to_owned(),
                    FontId::proportional(12.0),
                    text_primary(),
                )
                .size()
                .x;
            let browse_w = (browse_text_w + 40.0).max(108.0);
            let (browse_rect, browse_resp) =
                ui.allocate_exact_size(Vec2::new(browse_w, row_h), Sense::click());
            paint_swept_pill_box(
                ui.painter(),
                browse_rect,
                7.0,
                browse_resp.hovered(),
                false,
            );
            paint_icon(
                ui.painter(),
                Rect::from_center_size(
                    Pos2::new(browse_rect.left() + 15.0, browse_rect.center().y),
                    Vec2::splat(13.0),
                ),
                UiIcon::Folder,
                text_muted(),
            );
            ui.painter().text(
                Pos2::new(browse_rect.left() + 27.0, browse_rect.center().y),
                egui::Align2::LEFT_CENTER,
                browse_lbl,
                FontId::proportional(12.0),
                text_primary(),
            );
            if browse_resp
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                if let Some(chosen) = pick_exe_file_dialog() {
                    *add_out = Some(chosen);
                    interacted = true;
                }
            }
        });
    });

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(44.0);
        if entries.is_empty() {
            ui.label(
                RichText::new(tr_ui("None configured"))
                    .size(11.5)
                    .color(text_muted()),
            );
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                for (idx, item) in entries.iter().enumerate() {
                    let chip_text = format!("{item}  ×");
                    let text_w = ui
                        .painter()
                        .layout_no_wrap(chip_text.clone(), FontId::proportional(12.0), text_primary())
                        .size()
                        .x;
                    let w = (text_w + 20.0).clamp(58.0, 260.0);
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(w, 24.0), Sense::click());
                    ui.painter().rect_filled(
                        rect,
                        Rounding::same(12.0),
                        if resp.hovered() { card_hover() } else { pill_bg() },
                    );
                    ui.painter().rect_stroke(
                        rect,
                        Rounding::same(12.0),
                        Stroke::new(
                            1.0_f32,
                            if resp.hovered() {
                                accent.color()
                            } else {
                                border_col()
                            },
                        ),
                    );
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        chip_text,
                        FontId::proportional(12.0),
                        text_primary(),
                    );
                    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        *remove_out = Some(idx);
                        interacted = true;
                    }
                }
            });
        }
    });
    interacted
}

fn popover_check_item(
    ui: &mut Ui,
    title: &str,
    subtitle: Option<&str>,
    selected: bool,
    accent: ThemeAccent,
) -> bool {
    popover_check_item_enabled(ui, title, subtitle, selected, accent, true)
}

fn popover_check_item_enabled(
    ui: &mut Ui,
    title: &str,
    subtitle: Option<&str>,
    selected: bool,
    accent: ThemeAccent,
    enabled: bool,
) -> bool {
    let title = tr_ui(title);
    let subtitle = subtitle.map(tr_ui);
    let h = if subtitle.is_some() { 42.0 } else { 28.0 };
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), sense);
    if selected {
        ui.painter().rect_filled(rect, Rounding::same(6.0), accent.soft_bg());
    } else if enabled && resp.hovered() {
        ui.painter().rect_filled(rect, Rounding::same(6.0), card_hover());
    }

    let fg = if enabled { text_primary() } else { text_dim() };
    let sub_fg = if enabled { text_muted() } else { text_dim() };
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let text_max = (rect.width() - 34.0).max(24.0);
    let title_font = FontId::proportional(12.0);
    let sub_font = FontId::proportional(11.0);

    if let Some(sub) = subtitle {
        painter.text(
            Pos2::new(rect.left() + 10.0, rect.top() + 13.5),
            egui::Align2::LEFT_CENTER,
            fit_text_width(&painter, title, title_font.clone(), text_max),
            title_font,
            fg,
        );
        painter.text(
            Pos2::new(rect.left() + 10.0, rect.top() + 29.0),
            egui::Align2::LEFT_CENTER,
            fit_text_width(&painter, sub, sub_font, text_max),
            FontId::proportional(11.0),
            sub_fg,
        );
    } else {
        painter.text(
            Pos2::new(rect.left() + 10.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            fit_text_width(&painter, title, title_font.clone(), text_max),
            title_font,
            fg,
        );
    }

    if selected {
        let chk =
            Rect::from_center_size(Pos2::new(rect.right() - 14.0, rect.center().y), Vec2::splat(11.0));
        paint_icon(&painter, chk, UiIcon::Check, accent.color());
    }
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
    } else {
        false
    }
}

fn fit_text_width(painter: &egui::Painter, text: &str, font: FontId, max_w: f32) -> String {
    if max_w <= 0.0 {
        return String::new();
    }
    let galley = painter.layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE);
    if galley.size().x <= max_w {
        return text.to_owned();
    }
    let mut trimmed = text.to_owned();
    while !trimmed.is_empty() {
        trimmed.pop();
        let candidate = format!("{}…", trimmed.trim_end());
        let probe = painter.layout_no_wrap(candidate.clone(), font.clone(), Color32::WHITE);
        if probe.size().x <= max_w {
            return candidate;
        }
    }
    String::new()
}

fn popover_simple_item(ui: &mut Ui, title: &str) -> bool {
    let title = tr_ui(title);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, Rounding::same(6.0), card_hover());
    }
    ui.painter().text(
        Pos2::new(rect.left() + 10.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        FontId::proportional(12.0),
        text_primary(),
    );
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn truncate_text(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars || max_chars < 2 {
        s.to_owned()
    } else {
        let mut out: String = s.chars().take(max_chars - 1).collect();
        out.push('…');
        out
    }
}

fn compute_clip_flash_alpha(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) -> f32 {
    let Some(start) = state.clip_flash_start else {
        return 0.0;
    };
    let dt = (now_secs - start) as f32;
    if dt < 0.0 {
        return 0.0;
    }
    if dt >= 1.10 {
        state.clip_flash_start = None;
        return 0.0;
    }
    ctx.request_repaint();
    if dt < 0.18 {
        let u = (dt / 0.18).clamp(0.0, 1.0);
        u * u * (3.0 - 2.0 * u)
    } else {
        let v = ((dt - 0.18) / 0.92).clamp(0.0, 1.0);
        0.5 * (1.0 + (std::f32::consts::PI * v).cos())
    }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let lerp_u8 = |x: u8, y: u8| -> u8 {
        ((x as f32) + ((y as f32) - (x as f32)) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgba_unmultiplied(
        lerp_u8(a.r(), b.r()),
        lerp_u8(a.g(), b.g()),
        lerp_u8(a.b(), b.b()),
        lerp_u8(a.a(), b.a()),
    )
}

fn render_player_controls_overlay(
    ui: &mut Ui,
    state: &mut RewindUiState,
    click_rect: Rect,
    ctrl_bounds: Rect,
    dur: f32,
    ac: Color32,
    hud_alpha: f32,
) {
    if hud_alpha > 0.01 {
        let vig_top = (ctrl_bounds.bottom() - 72.0).max(ctrl_bounds.top());
        let vig_mid = (ctrl_bounds.bottom() - 32.0).max(vig_top);
        let mut vig = egui::Mesh::default();
        let clear = Color32::from_rgba_unmultiplied(0, 0, 0, 0);
        let mid = Color32::from_rgba_unmultiplied(0, 0, 0, (92.0 * hud_alpha) as u8);
        let dark = Color32::from_rgba_unmultiplied(0, 0, 0, (204.0 * hud_alpha) as u8);
        vig.colored_vertex(Pos2::new(ctrl_bounds.left(), vig_top), clear);
        vig.colored_vertex(Pos2::new(ctrl_bounds.right(), vig_top), clear);
        vig.colored_vertex(Pos2::new(ctrl_bounds.right(), vig_mid), mid);
        vig.colored_vertex(Pos2::new(ctrl_bounds.left(), vig_mid), mid);
        vig.colored_vertex(ctrl_bounds.right_bottom(), dark);
        vig.colored_vertex(ctrl_bounds.left_bottom(), dark);
        vig.add_triangle(0, 1, 2);
        vig.add_triangle(0, 2, 3);
        vig.add_triangle(3, 2, 4);
        vig.add_triangle(3, 4, 5);
        ui.painter().add(vig);
    }

    let play_click_rect = Rect::from_min_max(
        click_rect.left_top(),
        Pos2::new(click_rect.right(), (ctrl_bounds.bottom() - 62.0).max(click_rect.top())),
    );
    let play_click_resp =
        ui.interact(play_click_rect, Id::new("video_surface_click"), Sense::click_and_drag());
    let pressed_on_video = state.active_popup == ActivePopup::None
        && play_click_resp.hovered()
        && ui.input(|i| i.pointer.primary_pressed());
    if play_click_resp.double_clicked() {
        state.modal_fullscreen = !state.modal_fullscreen;
    } else if pressed_on_video {
        state.player_playing = !state.player_playing;
        if let Some(dec) = &state.decoder {
            dec.set_playing(state.player_playing);
        }
    }
    let _ = play_click_resp.on_hover_cursor(CursorIcon::PointingHand);

    if hud_alpha <= 0.01 {
        return;
    }

    ui.scope(|ui| {
        ui.multiply_opacity(hud_alpha);
        let scrub_rect = Rect::from_min_max(
            Pos2::new(ctrl_bounds.left() + 14.0, ctrl_bounds.bottom() - 56.0),
            Pos2::new(ctrl_bounds.right() - 14.0, ctrl_bounds.bottom() - 40.0),
        );
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(scrub_rect), |ui| {
            ui.set_opacity(hud_alpha);
            let t_min = state.trim_start_secs.clamp(0.0, dur);
            let t_max = state.trim_end_secs.clamp((t_min + 0.1).min(dur), dur);
            let mut pos = state.player_pos_secs.clamp(t_min, t_max);
            if custom_slider_ex(ui, "player_scrub", &mut pos, 0.0, dur, ac, 1.25, 4.0) {
                let clamped = pos.clamp(t_min, t_max);
                state.player_pos_secs = clamped;
                ui.ctx().request_repaint();
                let c_id = state.selected_clip_id.unwrap_or(0);
                let t_now = ui.input(|i| i.time);
                ui.ctx().data_mut(|d| d.insert_temp(Id::new(("player_scrub_drag", c_id)), true));
                let throttle_id = Id::new(("player_scrub_last_seek", c_id));
                let last_seek = ui.ctx().data(|d| d.get_temp::<f64>(throttle_id).unwrap_or(-10.0));
                if (t_now - last_seek) >= 0.05 {
                    ui.ctx().data_mut(|d| d.insert_temp(throttle_id, t_now));
                    if let Some(dec) = &state.decoder {
                        dec.seek(clamped);
                    }
                }
            }
            let c_id = state.selected_clip_id.unwrap_or(0);
            let is_dragging = ui.ctx().data(|d| {
                d.get_temp::<bool>(Id::new(("player_scrub_drag", c_id)))
                    .unwrap_or(false)
            });
            if !is_dragging {
                if let Some(ptr) = ui.input(|i| i.pointer.hover_pos()) {
                    if scrub_rect.expand2(Vec2::new(0.0, 6.0)).contains(ptr) && dur > 0.2 {
                        if state.hover_preview.is_none() {
                            if let Some(fp) = &state.hover_preview_path {
                                state.hover_preview = rewind::player::HoverPreviewDecoder::open(
                                    std::path::Path::new(fp),
                                    Some(ui.ctx().clone()),
                                );
                            }
                        }
                        if let Some(hp) = &state.hover_preview {
                            let frac = ((ptr.x - scrub_rect.left()) / scrub_rect.width().max(1.0)).clamp(0.0, 1.0);
                            let hov_t = frac * dur;
                            let bucket_step = if dur > 45.0 { 1.0_f32 } else { 0.5_f32 };
                            let bucket = (hov_t / bucket_step).round() as u32;
                            let bucket_t = (bucket as f32) * bucket_step;
                            let now_t = ui.input(|i| i.time);
                            let debounce = if state.is_eco_active() || state.player_playing {
                                0.18
                            } else {
                                0.045
                            };
                            if !state.hover_preview_cache.iter().any(|(b, _)| *b == bucket)
                                && state.hover_preview_bucket.map(|(b, _)| b) != Some(bucket)
                                && (now_t - state.hover_preview_requested_at) >= debounce
                            {
                                state.hover_preview_bucket = Some((bucket, bucket_t));
                                state.hover_preview_requested_at = now_t;
                                hp.request(bucket, bucket_t);
                            }
                            let tex_opt = state
                                .hover_preview_cache
                                .iter()
                                .min_by_key(|(b, _)| b.abs_diff(bucket))
                                .map(|(_, t)| t);
                            let card_w = 144.0_f32;
                            let card_h = 81.0_f32;
                            let cx = ptr.x.clamp(
                                scrub_rect.left() + card_w * 0.5,
                                scrub_rect.right() - card_w * 0.5,
                            );
                            let card_r = Rect::from_min_size(
                                Pos2::new(cx - card_w * 0.5, scrub_rect.top() - card_h - 10.0),
                                Vec2::new(card_w, card_h),
                            );
                            ui.painter().rect_filled(
                                card_r.expand(2.0),
                                Rounding::same(8.0),
                                Color32::from_rgba_unmultiplied(11, 11, 13, 240),
                            );
                            ui.painter().rect_stroke(
                                card_r.expand(2.0),
                                Rounding::same(8.0),
                                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 30)),
                            );
                            if let Some(tex) = tex_opt {
                                paint_rounded_image(
                                    ui.painter(),
                                    tex.id(),
                                    card_r,
                                    Rounding::same(6.0),
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            }
                            ui.painter().rect_stroke(
                                card_r,
                                Rounding::same(6.0),
                                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 40)),
                            );
                            let ts_lbl = format_m_ss(hov_t);
                            let pill_r = Rect::from_center_size(
                                Pos2::new(card_r.center().x, card_r.bottom() - 10.0),
                                Vec2::new(44.0, 15.0),
                            );
                            ui.painter().rect_filled(
                                pill_r,
                                Rounding::same(4.0),
                                Color32::from_rgba_unmultiplied(8, 10, 14, 210),
                            );
                            ui.painter().text(
                                pill_r.center(),
                                egui::Align2::CENTER_CENTER,
                                ts_lbl,
                                FontId::monospace(10.0),
                                text_primary(),
                            );
                        }
                    }
                }
            }
        });

        let ctrl_rect = Rect::from_min_max(
            Pos2::new(ctrl_bounds.left() + 14.0, ctrl_bounds.bottom() - 36.0),
            Pos2::new(ctrl_bounds.right() - 14.0, ctrl_bounds.bottom() - 8.0),
        );
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(ctrl_rect), |ui| {
            ui.set_opacity(hud_alpha);
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;

                let (pp_r, pp_resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click_and_drag());
                ui.painter().rect_filled(
                    pp_r,
                    Rounding::same(8.0),
                    if pp_resp.hovered() {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 24)
                    } else {
                        Color32::TRANSPARENT
                    },
                );
                paint_icon(
                    ui.painter(),
                    pp_r.shrink(7.0),
                    if state.player_playing {
                        UiIcon::Pause
                    } else {
                        UiIcon::Play
                    },
                    text_primary(),
                );
                let pp_pressed = pp_resp.on_hover_cursor(CursorIcon::PointingHand).hovered()
                    && ui.input(|i| i.pointer.primary_pressed());
                if pp_pressed {
                    state.player_playing = !state.player_playing;
                    if let Some(dec) = &state.decoder {
                        dec.set_playing(state.player_playing);
                    }
                }

                let (spk_r, spk_resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                ui.painter().rect_filled(
                    spk_r,
                    Rounding::same(8.0),
                    if spk_resp.hovered() {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 24)
                    } else {
                        Color32::TRANSPARENT
                    },
                );
                paint_icon(
                    ui.painter(),
                    spk_r.shrink(7.0),
                    UiIcon::Speaker,
                    if state.player_muted {
                        text_muted()
                    } else {
                        text_primary()
                    },
                );
                if spk_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    state.player_muted = !state.player_muted;
                    if !state.player_muted && state.player_volume <= 0.01 {
                        state.player_volume = 0.85;
                    }
                }

                let mut vol = if state.player_muted {
                    0.0
                } else {
                    state.player_volume
                };
                ui.allocate_ui(Vec2::new(82.0, 18.0), |ui| {
                    if custom_slider_ex(ui, "player_vol_slider", &mut vol, 0.0, 1.0, ac, 1.25, 3.5) {
                        state.player_volume = vol;
                        state.player_muted = vol <= 0.01;
                    }
                });

                ui.label(
                    RichText::new(format!(
                        "{} / {}",
                        format_m_ss(state.player_pos_secs),
                        format_m_ss(dur)
                    ))
                    .size(12.0)
                    .color(text_primary()),
                );

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (fs_r, fs_resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                    ui.painter().rect_filled(
                        fs_r,
                        Rounding::same(8.0),
                        if fs_resp.hovered() {
                            Color32::from_rgba_unmultiplied(255, 255, 255, 24)
                        } else {
                            Color32::TRANSPARENT
                        },
                    );
                    paint_icon(
                        ui.painter(),
                        fs_r.shrink(7.0),
                        if state.modal_fullscreen {
                            UiIcon::Minimize
                        } else {
                            UiIcon::Maximize
                        },
                        text_primary(),
                    );
                    let fs_tip = if state.modal_fullscreen {
                        "Exit Fullscreen (Esc)"
                    } else {
                        "Fullscreen (F)"
                    };
                    if fs_resp
                        .on_hover_text(fs_tip)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        state.modal_fullscreen = !state.modal_fullscreen;
                    }
                });
            });
        });
    });
}

fn render_clip_context_menu(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    if is_medal_theme() {
        render_medal_clip_context_menu(ctx, state, now_secs);
        return;
    }
    let Some((clip_id, raw_pos)) = state.clip_context_menu else {
        return;
    };
    let Some(clip) = state.snapshot.clips.iter().find(|c| c.id == clip_id).cloned() else {
        state.clip_context_menu = None;
        return;
    };

    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        state.clip_context_menu = None;
        return;
    }

    let screen = ctx.screen_rect();
    let menu_size = Vec2::new(196.0, 158.0);
    let anim_t = anim_open_progress(
        ctx,
        Id::new("ctx_menu_open_anim"),
        clip_id as u64,
        now_secs,
        0.14,
    );
    let eased = 1.0 - (1.0 - anim_t).powi(3);
    let cx = raw_pos.x.clamp(8.0, (screen.right() - menu_size.x - 8.0).max(8.0));
    let cy = raw_pos.y.clamp(8.0, (screen.bottom() - menu_size.y - 8.0).max(8.0));
    let dx = if raw_pos.x > cx + 2.0 { 12.0 } else { -12.0 };
    let dy = if raw_pos.y > cy + 2.0 { 10.0 } else { -10.0 };
    let pos = Pos2::new(cx + (1.0 - eased) * dx, cy + (1.0 - eased) * dy);
    let menu_rect = Rect::from_min_size(pos, menu_size);

    egui::Area::new(Id::new("clip_context_menu"))
        .order(Order::Tooltip)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            ui.set_opacity(anim_t);
            egui::Frame::none()
                .fill(Color32::from_rgba_unmultiplied(20, 20, 22, 232))
                .stroke(Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                ))
                .rounding(Rounding::same(9.0))
                .inner_margin(Margin::same(5.0))
                .shadow(Shadow {
                    offset: Vec2::new(0.0, 14.0),
                    blur: 32.0,
                    spread: 4.0,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, (175.0 * anim_t) as u8),
                })
                .show(ui, |ui| {
                    ui.set_min_size(menu_size - Vec2::splat(10.0));
                    ui.set_max_width(menu_size.x - 10.0);
                    ui.spacing_mut().item_spacing.y = 2.0;

                    if context_menu_item(ui, UiIcon::Edit, "Edit Clip Name", text_primary()) {
                        state.rename_modal_clip = Some((clip_id, clip.title.clone()));
                        state.rename_modal_just_opened = true;
                        state.clip_context_menu = None;
                    }

                    if context_menu_item(ui, UiIcon::Link, "Share Clip", text_primary()) {
                        let copied = rewind::win_ffi::copy_file_to_clipboard(&clip.file_path);
                        state.status_banner = Some((
                            if copied {
                                "Clip copied. Press Ctrl+V to share".to_owned()
                            } else {
                                "Failed to copy clip to clipboard".to_owned()
                            },
                            now_secs,
                        ));
                        state.clip_context_menu = None;
                    }

                    if context_menu_item(ui, UiIcon::Folder, tr_ui("Show in folder"), text_primary()) {
                        reveal_clip_with_toast(state, &clip.file_path, now_secs);
                        state.clip_context_menu = None;
                    }

                    let last_preset = state.last_export_preset();
                    let disc_tip =
                        export_long_clip_warning(&clip, clip.duration_secs, last_preset);
                    let menu_label = format!(
                        "{}: {}",
                        tr_ui("Export"),
                        tr_ui(&last_preset.short_label(
                            state.snapshot.config.custom_export_cap_mb
                        ))
                    );
                    if context_menu_item_ex(
                        ui,
                        UiIcon::Codec,
                        &menu_label,
                        text_primary(),
                        true,
                        disc_tip.as_deref(),
                    ) {
                        state.start_last_export(&clip, None, now_secs);
                        state.clip_context_menu = None;
                    }

                    let (div_r, _) =
                        ui.allocate_exact_size(Vec2::new(ui.available_width(), 5.0), Sense::hover());
                    ui.painter().line_segment(
                        [
                            Pos2::new(div_r.left() + 4.0, div_r.center().y),
                            Pos2::new(div_r.right() - 4.0, div_r.center().y),
                        ],
                        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 20)),
                    );

                    let del_col = Color32::from_rgb(244, 63, 94);
                    if context_menu_item(ui, UiIcon::Trash, "Delete", del_col) {
                        state.clip_context_menu = None;
                        state.dispatch_ipc(IpcRequest::DeleteClip { id: clip_id }, now_secs);
                    }
                });
        });

    let opened_this_frame = ctx
        .data_mut(|d| {
            let k = Id::new("ctx_menu_opened_frame");
            let v = d.get_temp::<bool>(k).unwrap_or(false);
            d.insert_temp(k, false);
            v
        });
    let clicked_outside = !opened_this_frame
        && ctx.input(|i| {
            (i.pointer.primary_clicked() || i.pointer.secondary_clicked())
                && i.pointer
                    .interact_pos()
                    .map(|p| !menu_rect.contains(p))
                    .unwrap_or(true)
        });
    if clicked_outside {
        state.clip_context_menu = None;
    }
}

#[derive(Clone, Copy)]
enum MedalMenuRight {
    None,
    Star(bool),
    Arrow,
}

fn medal_menu_row(
    ui: &mut Ui,
    label: &str,
    color: Color32,
    right: MedalMenuRight,
) -> (bool, Rect) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    if resp.hovered() {
        ui.painter().rect_filled(
            rect,
            Rounding::ZERO,
            Color32::from_rgb(0x2C, 0x2C, 0x2E),
        );
    }
    ui.painter().text(
        Pos2::new(rect.left() + 16.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        medal_semibold(13.5),
        color,
    );
    match right {
        MedalMenuRight::None => {}
        MedalMenuRight::Star(filled) => {
            let r = Rect::from_center_size(
                Pos2::new(rect.right() - 22.0, rect.center().y),
                Vec2::splat(16.0),
            );
            paint_icon_stroke(
                ui.painter(),
                r,
                if filled {
                    UiIcon::StarFilled
                } else {
                    UiIcon::StarOutline
                },
                if filled {
                    MEDAL_PRIMARY
                } else {
                    Color32::from_rgb(0x8E, 0x8E, 0x93)
                },
                1.5,
            );
        }
        MedalMenuRight::Arrow => {
            let r = Rect::from_center_size(
                Pos2::new(rect.right() - 22.0, rect.center().y),
                Vec2::splat(13.0),
            );
            paint_icon_stroke(
                ui.painter(),
                r,
                UiIcon::ChevronRight,
                Color32::from_rgb(0xB3, 0xB1, 0xB6),
                1.6,
            );
        }
    }
    let clicked = resp.on_hover_cursor(CursorIcon::PointingHand).clicked();
    (clicked, rect)
}

fn medal_menu_separator(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 9.0), Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(rect.left() + 10.0, rect.center().y),
            Pos2::new(rect.right() - 10.0, rect.center().y),
        ],
        Stroke::new(1.0_f32, Color32::from_rgb(0x34, 0x34, 0x37)),
    );
}

fn render_medal_clip_context_menu(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    let Some((clip_id, raw_pos)) = state.clip_context_menu else {
        return;
    };
    let Some(clip) = state.snapshot.clips.iter().find(|c| c.id == clip_id).cloned() else {
        state.clip_context_menu = None;
        return;
    };
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        state.clip_context_menu = None;
        return;
    }
    let screen = ctx.screen_rect();
    let games = state.dynamic_games();
    let has_games = !games.is_empty();
    let item_h = 36.0_f32;
    let sep_h = 9.0_f32;
    let pad_y = 6.0_f32;
    let menu_w = 214.0_f32;
    let rows = if has_games { 7.0 } else { 6.0 };
    let menu_h = pad_y * 2.0 + item_h * rows + sep_h * 3.0;
    let anim_t = anim_open_progress(
        ctx,
        Id::new("ctx_menu_open_anim"),
        clip_id as u64,
        now_secs,
        0.14,
    );
    let eased = 1.0 - (1.0 - anim_t).powi(3);
    let cx = raw_pos
        .x
        .clamp(8.0, (screen.right() - menu_w - 8.0).max(8.0));
    let cy = raw_pos
        .y
        .clamp(8.0, (screen.bottom() - menu_h - 8.0).max(8.0));
    let dx = if raw_pos.x > cx + 2.0 { 12.0 } else { -12.0 };
    let dy = if raw_pos.y > cy + 2.0 { 10.0 } else { -10.0 };
    let pos = Pos2::new(cx + (1.0 - eased) * dx, cy + (1.0 - eased) * dy);
    let menu_rect = Rect::from_min_size(pos, Vec2::new(menu_w, menu_h));
    let danger = Color32::from_rgb(0xFF, 0x5A, 0x3C);
    let mut pending: Option<String> = None;
    let mut game_row_rect: Option<Rect> = None;

    egui::Area::new(Id::new("clip_context_menu"))
        .order(Order::Tooltip)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            ui.set_opacity(anim_t);
            egui::Frame::none()
                .fill(Color32::from_rgba_unmultiplied(29, 29, 31, 250))
                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(0x34, 0x34, 0x37)))
                .rounding(Rounding::same(4.0))
                .inner_margin(Margin::symmetric(0.0, pad_y))
                .shadow(Shadow {
                    offset: Vec2::new(0.0, 12.0),
                    blur: 28.0,
                    spread: 2.0,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, (170.0 * anim_t) as u8),
                })
                .show(ui, |ui| {
                    ui.set_width(menu_w);
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    if medal_menu_row(ui, "Copy", MEDAL_PRIMARY, MedalMenuRight::None).0 {
                        pending = Some("copy".to_owned());
                    }
                    if medal_menu_row(ui, "Send to Discord", MEDAL_PRIMARY, MedalMenuRight::None).0 {
                        pending = Some("discord".to_owned());
                    }
                    if medal_menu_row(ui, "Move to Trash", danger, MedalMenuRight::None).0 {
                        pending = Some("trash".to_owned());
                    }
                    medal_menu_separator(ui);
                    if medal_menu_row(
                        ui,
                        "Favorite",
                        MEDAL_PRIMARY,
                        MedalMenuRight::Star(clip.favorite),
                    )
                    .0
                    {
                        pending = Some("fav".to_owned());
                    }
                    if has_games {
                        let (clicked, rect) = medal_menu_row(
                            ui,
                            "Game",
                            MEDAL_PRIMARY,
                            MedalMenuRight::Arrow,
                        );
                        game_row_rect = Some(rect);
                        if clicked {
                            pending = Some("game_open".to_owned());
                        }
                    }
                    medal_menu_separator(ui);
                    if medal_menu_row(ui, "Open in Editor", MEDAL_PRIMARY, MedalMenuRight::None).0 {
                        pending = Some("editor".to_owned());
                    }
                    medal_menu_separator(ui);
                    if medal_menu_row(ui, "Select", MEDAL_PRIMARY, MedalMenuRight::None).0 {
                        pending = Some("select".to_owned());
                    }
                });
        });

    let mut extra_rect = Rect::NOTHING;
    if has_games {
        let sub_id = Id::new("medal_ctx_game_submenu_rect");
        let prev_rect = ctx
            .data(|d| d.get_temp::<Rect>(sub_id))
            .unwrap_or(Rect::NOTHING);
        let pointer = ctx.input(|i| i.pointer.hover_pos());
        let over_game = match (pointer, game_row_rect) {
            (Some(p), Some(r)) => r.contains(p),
            _ => false,
        };
        let over_sub = match pointer {
            Some(p) => prev_rect.contains(p),
            None => false,
        };
        let show_sub = over_game || over_sub;
        if show_sub {
            let row = game_row_rect.unwrap_or(menu_rect);
            let sub_w = 220.0_f32;
            let sub_rows = games.len().min(10) as f32;
            let sub_h = pad_y * 2.0 + sub_rows * item_h;
            let sub_x = if menu_rect.right() + sub_w + 8.0 <= screen.right() {
                menu_rect.right() + 2.0
            } else {
                menu_rect.left() - sub_w - 2.0
            };
            let sub_y = row.top().clamp(8.0, (screen.bottom() - sub_h - 8.0).max(8.0));
            let sub_pos = Pos2::new(sub_x, sub_y);
            let sub_rect = Rect::from_min_size(sub_pos, Vec2::new(sub_w, sub_h));
            extra_rect = sub_rect;
            egui::Area::new(Id::new("medal_ctx_game_submenu"))
                .order(Order::Tooltip)
                .fixed_pos(sub_pos)
                .show(ctx, |ui| {
                    egui::Frame::none()
                        .fill(Color32::from_rgba_unmultiplied(29, 29, 31, 250))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(0x34, 0x34, 0x37)))
                        .rounding(Rounding::same(4.0))
                        .inner_margin(Margin::symmetric(0.0, pad_y))
                        .shadow(Shadow {
                            offset: Vec2::new(0.0, 12.0),
                            blur: 28.0,
                            spread: 2.0,
                            color: Color32::from_rgba_unmultiplied(0, 0, 0, (170.0 * anim_t) as u8),
                        })
                        .show(ui, |ui| {
                            ui.set_width(sub_w);
                            ui.spacing_mut().item_spacing = Vec2::ZERO;
                            for game in games.iter().take(10) {
                                let active = clip.game == game.name;
                                let (clicked, _) = medal_menu_row(
                                    ui,
                                    &truncate_text(&game.name, 24),
                                    if active { MEDAL_PRIMARY } else { MEDAL_TOP_SECONDARY },
                                    MedalMenuRight::None,
                                );
                                if clicked {
                                    pending = Some(format!("game:{}", game.name));
                                }
                            }
                        });
                });
        }
        ctx.data_mut(|d| d.insert_temp(sub_id, extra_rect));
    }

    match pending.as_deref() {
        Some("copy") => {
            let copied = copy_file_to_clipboard(&clip.file_path);
            state.status_banner = Some((
                if copied {
                    "Clip copied. Press Ctrl+V to share".to_owned()
                } else {
                    "Failed to copy clip to clipboard".to_owned()
                },
                now_secs,
            ));
            state.clip_context_menu = None;
        }
        Some("discord") => {
            let preset = rewind::transcoder::preset_for_kind(
                rewind::transcoder::ExportPresetKind::Discord,
                state.snapshot.config.custom_export_cap_mb,
            );
            state.start_export(&clip, preset, None, now_secs);
            state.clip_context_menu = None;
        }
        Some("trash") => {
            state.dispatch_ipc(IpcRequest::DeleteClip { id: clip_id }, now_secs);
            state.clip_context_menu = None;
        }
        Some("fav") => {
            state.dispatch_ipc(IpcRequest::ToggleFavorite { id: clip_id }, now_secs);
            state.clip_context_menu = None;
        }
        Some("editor") => {
            ctx.data_mut(|d| d.remove::<Rect>(Id::new("medal_modal_origin_rect")));
            state.open_clip_modal_with_ctx(ctx, &clip, now_secs);
            state.modal_editor_open = true;
            state.clip_context_menu = None;
        }
        Some("select") => {
            state.bulk_delete_confirm = false;
            if !state.selected_clips.contains(&clip_id) {
                state.selected_clips.push(clip_id);
            }
            if state.clip_select_anchor.is_none() {
                state.clip_select_anchor = state
                    .snapshot
                    .clips
                    .iter()
                    .position(|c| c.id == clip_id);
            }
            state.clip_context_menu = None;
        }
        Some("game_open") => {}
        Some(other) => {
            if let Some(name) = other.strip_prefix("game:") {
                state.filter_pill = FilterPill::Game(name.to_owned());
                state.navigate(NavTab::AllClips);
                state.clip_context_menu = None;
            }
        }
        None => {}
    }

    let hit_rect = menu_rect.union(extra_rect);
    let opened_this_frame = ctx
        .data_mut(|d| {
            let k = Id::new("ctx_menu_opened_frame");
            let v = d.get_temp::<bool>(k).unwrap_or(false);
            d.insert_temp(k, false);
            v
        });
    let clicked_outside = !opened_this_frame
        && ctx.input(|i| {
            (i.pointer.primary_clicked() || i.pointer.secondary_clicked())
                && i.pointer
                    .interact_pos()
                    .map(|p| !hit_rect.contains(p))
                    .unwrap_or(true)
        });
    if clicked_outside {
        state.clip_context_menu = None;
    }
}

fn context_menu_item(ui: &mut Ui, icon: UiIcon, label: &str, color: Color32) -> bool {
    context_menu_item_ex(ui, icon, label, color, true, None)
}

fn context_menu_item_ex(
    ui: &mut Ui,
    icon: UiIcon,
    label: &str,
    color: Color32,
    enabled: bool,
    tooltip: Option<&str>,
) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), sense);
    if enabled && resp.hovered() {
        ui.painter().rect_filled(
            rect,
            Rounding::same(6.0),
            Color32::from_rgba_unmultiplied(255, 255, 255, 15),
        );
    }
    let ic_r = Rect::from_center_size(Pos2::new(rect.left() + 16.0, rect.center().y), Vec2::splat(13.0));
    paint_icon(ui.painter(), ic_r, icon, color);
    ui.painter().text(
        Pos2::new(rect.left() + 32.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        tr_ui(label),
        FontId::proportional(13.0),
        color,
    );
    let resp = if let Some(tip) = tooltip {
        resp.on_hover_text(tip)
    } else {
        resp
    };
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
    } else {
        false
    }
}

fn render_close_notice_modal(ctx: &egui::Context, state: &mut RewindUiState) {
    if !state.show_close_recording_notice {
        return;
    }

    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        state.show_close_recording_notice = false;
        return;
    }

    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let ac = accent.color();
    let screen = ctx.screen_rect();
    let modal_w = 430.0_f32.min(screen.width() - 48.0);
    let modal_h = 160.0_f32;
    let modal_rect = Rect::from_center_size(screen.center(), Vec2::new(modal_w, modal_h));

    egui::Area::new(Id::new("close_recording_notice"))
        .order(Order::Tooltip)
        .fixed_pos(screen.left_top())
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            let _ = ui.interact(screen, Id::new("close_notice_backdrop"), Sense::click());
            ui.painter().rect_filled(
                screen,
                Rounding::ZERO,
                Color32::from_rgba_unmultiplied(6, 8, 13, 195),
            );

            ui.painter().rect_filled(
                modal_rect,
                Rounding::same(14.0),
                Color32::from_rgba_unmultiplied(20, 20, 22, 250),
            );
            ui.painter().rect_stroke(
                modal_rect,
                Rounding::same(14.0),
                Stroke::new(1.2_f32, ac),
            );

            ui.allocate_new_ui(
                egui::UiBuilder::new().max_rect(modal_rect.shrink2(Vec2::new(22.0, 18.0))),
                |ui| {
                    ui.vertical(|ui| {
                        let (notice_title, notice_body) = if state.snapshot.recording_active {
                            (
                                "Manual recording is active",
                                "Closing this window keeps Rewind recording in your system tray until you stop it via hotkey or tray menu.",
                            )
                        } else {
                            (
                                "Rewind is still running",
                                "Closing this window keeps Rewind running in your system tray so your hotkeys stay active. Open it anytime from the tray icon.",
                            )
                        };
                        ui.label(
                            RichText::new(tr_ui(notice_title))
                                .size(16.0)
                                .strong()
                                .color(text_primary()),
                        );
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(tr_ui(notice_body))
                                .size(13.0)
                                .color(text_muted()),
                        );
                        ui.add_space(16.0);
                        let chk_id = Id::new("dont_remind_close_chk");
                        let mut dont_remind = ui
                            .ctx()
                            .data_mut(|d| d.get_temp::<bool>(chk_id).unwrap_or(false));
                        ui.horizontal_centered(|ui| {
                            let chk_lbl = tr_ui("Don't remind me again");
                            let chk_tw = ui
                                .painter()
                                .layout_no_wrap(chk_lbl.to_owned(), FontId::proportional(12.0), text_muted())
                                .size()
                                .x;
                            let (c_rect, c_resp) = ui.allocate_exact_size(
                                Vec2::new((chk_tw + 30.0).max(166.0), 34.0),
                                Sense::click(),
                            );
                            let box_r = Rect::from_center_size(
                                Pos2::new(c_rect.left() + 9.0, c_rect.center().y),
                                Vec2::splat(16.0),
                            );
                            ui.painter().rect_filled(
                                box_r,
                                Rounding::same(4.0),
                                if dont_remind { ac } else { pill_bg() },
                            );
                            ui.painter().rect_stroke(
                                box_r,
                                Rounding::same(4.0),
                                Stroke::new(1.0_f32, if dont_remind { ac } else { border_col() }),
                            );
                            if dont_remind {
                                paint_icon(
                                    ui.painter(),
                                    box_r.shrink(3.0),
                                    UiIcon::Check,
                                    contrasting_fg(ac),
                                );
                            }
                            ui.painter().text(
                                Pos2::new(box_r.right() + 8.0, c_rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                tr_ui("Don't remind me again"),
                                FontId::proportional(12.0),
                                text_muted(),
                            );
                            if c_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                dont_remind = !dont_remind;
                                ui.ctx().data_mut(|d| d.insert_temp(chk_id, dont_remind));
                            }

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                let ok_fg = contrasting_fg(ac);
                                if modal_action_pill(
                                    ui,
                                    UiIcon::Check,
                                    "Okay",
                                    ok_fg,
                                    ac,
                                    ac,
                                    ok_fg,
                                ) {
                                    if dont_remind {
                                        state.snapshot.config.suppress_recording_close_prompt =
                                            true;
                                        state.push_config_update(ctx.input(|i| i.time));
                                    }
                                    state.show_close_recording_notice = false;
                                    state.allow_close_now = true;
                                    ctx.send_viewport_cmd(ViewportCommand::Close);
                                }
                                if modal_action_pill(
                                    ui,
                                    UiIcon::Close,
                                    "Cancel",
                                    text_primary(),
                                    pill_bg(),
                                    border_col(),
                                    text_muted(),
                                ) {
                                    state.show_close_recording_notice = false;
                                }
                            });
                        });
                    });
                },
            );
        });
}

fn paint_desktop_badge(painter: &egui::Painter, rect: Rect, color: Color32) {
    let s = rect.width().min(rect.height());
    let b = Rect::from_center_size(rect.center(), Vec2::splat(s));
    let x0 = b.left() + s * 0.04;
    let x1 = b.right() - s * 0.04;
    let r = (s * 0.10).clamp(1.2, 3.0);

    let top_rect = Rect::from_min_max(
        Pos2::new(x0, b.top() + s * 0.08),
        Pos2::new(x1, b.top() + s * 0.63),
    );
    painter.rect_filled(
        top_rect,
        Rounding {
            nw: r,
            ne: r,
            sw: 0.0,
            se: 0.0,
        },
        color,
    );

    let chin_rect = Rect::from_min_max(
        Pos2::new(x0, b.top() + s * 0.71),
        Pos2::new(x1, b.top() + s * 0.81),
    );
    painter.rect_filled(
        chin_rect,
        Rounding {
            nw: 0.0,
            ne: 0.0,
            sw: r,
            se: r,
        },
        color,
    );

    let cx = b.center().x;
    let stand = vec![
        Pos2::new(cx - s * 0.14, b.top() + s * 0.81),
        Pos2::new(cx + s * 0.14, b.top() + s * 0.81),
        Pos2::new(cx + s * 0.21, b.top() + s * 0.96),
        Pos2::new(cx - s * 0.21, b.top() + s * 0.96),
    ];
    painter.add(egui::Shape::convex_polygon(stand, color, Stroke::NONE));
}

fn paint_game_badge(
    ui: &mut Ui,
    state: &mut RewindUiState,
    rect: Rect,
    game_name: &str,
    accent: Color32,
) {
    if game_name.eq_ignore_ascii_case("Desktop") {
        paint_desktop_badge(ui.painter(), rect, Color32::from_rgb(186, 196, 214));
        return;
    }
    if game_name.eq_ignore_ascii_case("Rewind") {
        if let Some(tex) = &state.app_icon_texture {
            paint_rounded_image(
                ui.painter(),
                tex.id(),
                rect,
                Rounding::same(rect.width().min(rect.height()) * 0.22),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            return;
        }
    }
    if let Some(tex) = state.get_or_fetch_game_icon(ui.ctx(), game_name) {
        let rad = rect.width().min(rect.height()) * 0.5;
        paint_rounded_image(
            ui.painter(),
            tex.id(),
            rect,
            Rounding::same(rad),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        ui.painter().circle_stroke(
            rect.center(),
            rad,
            Stroke::new(0.8_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 28)),
        );
    } else {
        paint_game_badge_initial(ui.painter(), rect, game_name, accent);
    }
}

fn paint_preload_overlay(painter: &egui::Painter, rect: Rect, _pct: f32, accent: Color32) {
    let t = painter.ctx().input(|i| i.time);
    painter
        .ctx()
        .request_repaint_after(std::time::Duration::from_millis(16));

    painter.rect_filled(
        rect,
        Rounding::same(10.0),
        Color32::from_rgba_unmultiplied(8, 10, 14, 115),
    );

    let center = rect.center() - Vec2::new(0.0, 12.0);
    let r = 20.0_f32;
    painter.circle_stroke(
        center,
        r,
        Stroke::new(3.5_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 20)),
    );

    let tau = std::f32::consts::TAU;
    let base_rot = ((t / 2.0) as f32).fract() * tau;
    let phase = ((t / 1.45) as f32).fract();
    let ease = |x: f32| {
        let x = x.clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    };
    let (arc_span, arc_off) = if phase < 0.5 {
        let u = ease(phase * 2.0);
        (0.03 + u * 0.60, u * 0.24)
    } else {
        let u = ease((phase - 0.5) * 2.0);
        (0.63 - u * 0.60, 0.24 + u * 0.76)
    };

    let start_a = base_rot + arc_off * tau;
    let sweep = arc_span * tau;
    let steps = 32_usize;
    let pts: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let a = start_a + (i as f32 / steps as f32) * sweep;
            Pos2::new(center.x + a.cos() * r, center.y + a.sin() * r)
        })
        .collect();
    if let (Some(&first), Some(&last)) = (pts.first(), pts.last()) {
        painter.circle_filled(first, 1.75, accent);
        painter.circle_filled(last, 1.75, accent);
    }
    painter.add(egui::Shape::line(pts, Stroke::new(3.5_f32, accent)));

    painter.text(
        center + Vec2::new(0.0, 36.0),
        egui::Align2::CENTER_CENTER,
        "Loading",
        FontId::proportional(13.0),
        text_muted(),
    );
}

fn render_rename_clip_modal(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    let Some((clip_id, mut buf)) = state.rename_modal_clip.take() else {
        return;
    };

    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        state.rename_modal_just_opened = false;
        return;
    }

    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let ac = accent.color();
    let screen = ctx.screen_rect();
    let modal_w = 410.0_f32.min(screen.width() - 48.0);
    let modal_h = 166.0_f32;
    let modal_rect = Rect::from_center_size(screen.center(), Vec2::new(modal_w, modal_h));
    let mut keep_open = true;

    egui::Area::new(Id::new("rename_clip_modal"))
        .order(Order::Tooltip)
        .fixed_pos(screen.left_top())
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            let _ = ui.interact(screen, Id::new("rename_clip_backdrop"), Sense::click());
            ui.painter().rect_filled(
                screen,
                Rounding::ZERO,
                Color32::from_rgba_unmultiplied(6, 8, 13, 195),
            );

            ui.painter().rect_filled(
                modal_rect,
                Rounding::same(14.0),
                Color32::from_rgba_unmultiplied(20, 20, 22, 250),
            );
            ui.painter().rect_stroke(
                modal_rect,
                Rounding::same(14.0),
                Stroke::new(1.2_f32, ac),
            );

            ui.allocate_new_ui(
                egui::UiBuilder::new().max_rect(modal_rect.shrink2(Vec2::new(22.0, 18.0))),
                |ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(tr_ui("Edit Clip Name"))
                                .size(16.0)
                                .strong()
                                .color(text_primary()),
                        );
                        ui.add_space(12.0);
                        let resp = ui.add(
                            TextEdit::singleline(&mut buf)
                                .desired_width(ui.available_width())
                                .font(FontId::proportional(13.0)),
                        );
                        if state.rename_modal_just_opened {
                            resp.request_focus();
                            state.rename_modal_just_opened = false;
                        }
                        ui.add_space(16.0);
                        let enter = ui.input(|i| i.key_pressed(Key::Enter));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let ok_fg = contrasting_fg(ac);
                            let save_clicked = modal_action_pill(
                                ui,
                                UiIcon::Check,
                                "Save",
                                ok_fg,
                                ac,
                                ac,
                                ok_fg,
                            );
                            if (save_clicked || enter) && !buf.trim().is_empty() {
                                state.dispatch_ipc(
                                    IpcRequest::RenameClip {
                                        id: clip_id,
                                        title: buf.trim().to_owned(),
                                    },
                                    now_secs,
                                );
                                keep_open = false;
                            }
                            if modal_action_pill(
                                ui,
                                UiIcon::Close,
                                "Cancel",
                                text_primary(),
                                pill_bg(),
                                border_col(),
                                text_muted(),
                            ) {
                                keep_open = false;
                            }
                        });
                    });
                },
            );
        });

    if keep_open {
        state.rename_modal_clip = Some((clip_id, buf));
    }
}

fn format_bytes_human(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else {
        format!("{:.0} MB", (bytes as f64 / (1024.0 * 1024.0)).max(1.0))
    }
}

fn shadcn_button(
    ui: &mut Ui,
    label: &str,
    primary: bool,
    enabled: bool,
    size: Vec2,
) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let hovered = enabled && resp.hovered();
    let (bg, border, fg) = if !enabled {
        (
            Color32::from_rgb(24, 24, 27),
            Color32::from_rgb(39, 39, 42),
            Color32::from_rgb(113, 113, 122),
        )
    } else if primary {
        (
            if hovered {
                Color32::from_rgb(228, 228, 231)
            } else {
                Color32::from_rgb(250, 250, 250)
            },
            Color32::TRANSPARENT,
            Color32::from_rgb(9, 9, 11),
        )
    } else {
        (
            if hovered {
                Color32::from_rgb(39, 39, 42)
            } else {
                Color32::from_rgb(24, 24, 27)
            },
            Color32::from_rgb(39, 39, 42),
            Color32::from_rgb(244, 244, 245),
        )
    };
    ui.painter().rect_filled(rect, Rounding::same(6.0), bg);
    if border != Color32::TRANSPARENT {
        ui.painter()
            .rect_stroke(rect, Rounding::same(6.0), Stroke::new(1.0_f32, border));
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(12.0),
        fg,
    );
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
    } else {
        false
    }
}

fn render_external_import_body(
    ui: &mut Ui,
    state: &mut RewindUiState,
    ac: Color32,
    now_secs: f64,
    close_on_import: bool,
) {
    let zinc_border = Color32::from_rgb(39, 39, 42);
    let zinc_muted = Color32::from_rgb(161, 161, 170);

    if state.external_sources.is_empty() {
        let (empty_rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 92.0), Sense::hover());
        ui.painter().rect_filled(
            empty_rect,
            Rounding::same(8.0),
            Color32::from_rgb(15, 15, 18),
        );
        ui.painter().rect_stroke(
            empty_rect,
            Rounding::same(8.0),
            Stroke::new(1.0_f32, zinc_border),
        );
        ui.painter().text(
            Pos2::new(empty_rect.center().x, empty_rect.center().y - 9.0),
            egui::Align2::CENTER_CENTER,
            tr_ui("No external clippers detected"),
            FontId::proportional(13.0),
            Color32::from_rgb(228, 228, 231),
        );
        ui.painter().text(
            Pos2::new(empty_rect.center().x, empty_rect.center().y + 11.0),
            egui::Align2::CENTER_CENTER,
            tr_ui("Checked Medal, ShadowPlay, OBS, SteelSeries, Outplayed, and Game Bar"),
            FontId::proportional(11.0),
            zinc_muted,
        );
    } else {
        egui::ScrollArea::vertical()
            .max_height(210.0)
            .show(ui, |ui| {
                for i in 0..state.external_sources.len() {
                    let src = state.external_sources[i].clone();
                    let checked = state.external_selected.get(i).copied().unwrap_or(true);
                    let preview_open = state.external_preview_idx == Some(i);
                    let row_w = ui.available_width();
                    let (row_rect, row_resp) =
                        ui.allocate_exact_size(Vec2::new(row_w, 54.0), Sense::click());

                    let prev_lbl = tr_ui(if preview_open { "Hide" } else { "Preview" });
                    let prev_w = 60.0_f32;
                    let prev_rect = Rect::from_center_size(
                        Pos2::new(row_rect.right() - prev_w * 0.5 - 12.0, row_rect.center().y),
                        Vec2::new(prev_w, 26.0),
                    );
                    let prev_resp = ui.interact(
                        prev_rect,
                        Id::new(("ext_prev_btn", i)),
                        Sense::click(),
                    );
                    let hovered = row_resp.hovered() && !prev_resp.hovered();
                    let row_bg = if checked {
                        Color32::from_rgb(24, 24, 27)
                    } else if hovered {
                        Color32::from_rgb(20, 20, 24)
                    } else {
                        Color32::from_rgb(14, 14, 17)
                    };
                    let row_stroke = if checked {
                        Color32::from_rgb(63, 63, 70)
                    } else {
                        zinc_border
                    };
                    ui.painter().rect_filled(row_rect, Rounding::same(8.0), row_bg);
                    ui.painter()
                        .rect_stroke(row_rect, Rounding::same(8.0), Stroke::new(1.0_f32, row_stroke));

                    let chk_rect = Rect::from_center_size(
                        Pos2::new(row_rect.left() + 22.0, row_rect.center().y),
                        Vec2::splat(16.0),
                    );
                    if checked {
                        ui.painter().rect_filled(
                            chk_rect,
                            Rounding::same(4.0),
                            Color32::from_rgb(250, 250, 250),
                        );
                        paint_icon(
                            ui.painter(),
                            chk_rect.shrink(3.0),
                            UiIcon::Check,
                            Color32::from_rgb(9, 9, 11),
                        );
                    } else {
                        ui.painter().rect_stroke(
                            chk_rect,
                            Rounding::same(4.0),
                            Stroke::new(1.2_f32, Color32::from_rgb(82, 82, 91)),
                        );
                    }

                    let text_x = row_rect.left() + 42.0;
                    ui.painter().text(
                        Pos2::new(text_x, row_rect.top() + 18.0),
                        egui::Align2::LEFT_CENTER,
                        &src.app_name,
                        FontId::proportional(13.0),
                        Color32::from_rgb(250, 250, 250),
                    );
                    let badge_txt = format!(
                        "{} clips • {}",
                        src.clip_count,
                        format_bytes_human(src.total_bytes)
                    );
                    let badge_w = (badge_txt.len() as f32 * 6.4 + 18.0).max(86.0);
                    let badge_rect = Rect::from_center_size(
                        Pos2::new(prev_rect.left() - badge_w * 0.5 - 8.0, row_rect.center().y),
                        Vec2::new(badge_w, 24.0),
                    );
                    let folder_fit = fit_text_width(
                        ui.painter(),
                        src.folder.to_string_lossy().as_ref(),
                        FontId::proportional(11.0),
                        (badge_rect.left() - text_x - 8.0).max(40.0),
                    );
                    ui.painter().text(
                        Pos2::new(text_x, row_rect.top() + 36.0),
                        egui::Align2::LEFT_CENTER,
                        folder_fit,
                        FontId::proportional(11.0),
                        Color32::from_rgb(161, 161, 170),
                    );
                    ui.painter().rect_filled(
                        badge_rect,
                        Rounding::same(6.0),
                        Color32::from_rgb(39, 39, 42),
                    );
                    ui.painter().text(
                        badge_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        badge_txt,
                        FontId::proportional(11.0),
                        Color32::from_rgb(228, 228, 231),
                    );

                    ui.painter().rect_filled(
                        prev_rect,
                        Rounding::same(6.0),
                        if prev_resp.hovered() {
                            Color32::from_rgb(48, 48, 54)
                        } else {
                            Color32::from_rgb(24, 24, 27)
                        },
                    );
                    ui.painter().rect_stroke(
                        prev_rect,
                        Rounding::same(6.0),
                        Stroke::new(1.0_f32, zinc_border),
                    );
                    ui.painter().text(
                        prev_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        prev_lbl,
                        FontId::proportional(11.0),
                        Color32::from_rgb(228, 228, 231),
                    );

                    if prev_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        state.external_preview_idx = if preview_open { None } else { Some(i) };
                    } else if row_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        if let Some(slot) = state.external_selected.get_mut(i) {
                            *slot = !checked;
                        }
                    }

                    if preview_open {
                        ui.add_space(4.0);
                        egui::Frame::none()
                            .fill(Color32::from_rgb(13, 13, 16))
                            .stroke(Stroke::new(1.0_f32, zinc_border))
                            .rounding(Rounding::same(8.0))
                            .inner_margin(Margin::symmetric(10.0, 8.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                for clip in src.clips.iter().take(25) {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(&clip.file_name)
                                                .size(11.0)
                                                .color(Color32::from_rgb(228, 228, 231)),
                                        );
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            ui.label(
                                                RichText::new(format_bytes_human(clip.size_bytes))
                                                    .size(11.0)
                                                    .color(Color32::from_rgb(161, 161, 170)),
                                            );
                                            ui.add_space(6.0);
                                            ui.label(
                                                RichText::new(format!("-> {}", clip.target_game))
                                                    .size(11.0)
                                                    .color(ac),
                                            );
                                        });
                                    });
                                }
                                if src.clips.len() > 25 {
                                    ui.label(
                                        RichText::new(format!("+ {} more clip(s)", src.clips.len() - 25))
                                            .size(11.0)
                                            .color(zinc_muted),
                                    );
                                }
                            });
                    }
                    ui.add_space(6.0);
                }
            });
    }

    ui.add_space(10.0);
    let div_y = ui.cursor().top();
    ui.painter().line_segment(
        [
            Pos2::new(ui.available_rect_before_wrap().left(), div_y),
            Pos2::new(ui.available_rect_before_wrap().right(), div_y),
        ],
        Stroke::new(1.0_f32, zinc_border),
    );
    ui.add_space(14.0);

    ui.horizontal(|ui| {
        toggle_switch(
            ui,
            "ext_import_move_sw",
            &mut state.external_move_files,
            ac,
        );
        ui.add_space(6.0);
        ui.label(
            RichText::new(tr_ui("Move files"))
                .size(12.0)
                .color(Color32::from_rgb(228, 228, 231)),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let selected_folders: Vec<String> = state
                .external_sources
                .iter()
                .enumerate()
                .filter_map(|(i, s)| {
                    if state.external_selected.get(i).copied().unwrap_or(false) {
                        Some(s.folder.to_string_lossy().into_owned())
                    } else {
                        None
                    }
                })
                .collect();
            let sel_clips: usize = state
                .external_sources
                .iter()
                .enumerate()
                .filter_map(|(i, s)| {
                    if state.external_selected.get(i).copied().unwrap_or(false) {
                        Some(s.clip_count)
                    } else {
                        None
                    }
                })
                .sum();
            let imp_lbl = if sel_clips > 0 {
                format!("Import ({sel_clips})")
            } else {
                "Import Selected".to_owned()
            };
            if shadcn_button(
                ui,
                &imp_lbl,
                true,
                !selected_folders.is_empty(),
                Vec2::new(124.0, 34.0),
            ) {
                state.send_async(IpcRequest::ImportExternalClips {
                    folders: selected_folders,
                    move_files: state.external_move_files,
                });
                if close_on_import {
                    state.show_import_modal = false;
                }
            }
            ui.add_space(8.0);
            if shadcn_button(ui, "Browse Folder", false, true, Vec2::new(112.0, 34.0)) {
                if let Some(folder) = rewind::win_ffi::pick_folder_dialog("") {
                    if let Some(src) = rewind::library::inspect_clip_folder(
                        "Custom Folder",
                        std::path::Path::new(&folder),
                    ) {
                        if !state.external_sources.iter().any(|s| s.folder == src.folder) {
                            state.external_sources.push(src);
                            state.external_selected.push(true);
                        }
                    } else {
                        state.status_banner = Some((
                            "No .mp4 or .mkv clips found in that folder".to_owned(),
                            now_secs,
                        ));
                    }
                }
            }
        });
    });
}

fn render_import_modal(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    if !state.show_import_modal {
        return;
    }
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        state.show_import_modal = false;
        return;
    }
    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let ac = accent.color();
    let screen = ctx.screen_rect();
    let target_h = if state.external_sources.is_empty() {
        262.0
    } else if state.external_preview_idx.is_some() {
        410.0
    } else {
        (190.0 + (state.external_sources.len().min(3) as f32) * 60.0).min(360.0)
    };
    let card_h = ctx.animate_value_with_time(Id::new("import_modal_h"), target_h, 0.18);
    let mod_t = anim_open_progress(ctx, Id::new("import_modal_open"), 1, now_secs, 0.18);
    let card_rect = Rect::from_center_size(
        screen.center() + Vec2::new(0.0, (1.0 - mod_t) * 10.0),
        Vec2::new(540.0, card_h),
    );

    egui::Area::new(Id::new("rewind_import_modal"))
        .order(Order::Foreground)
        .fixed_pos(screen.left_top())
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            ui.painter()
                .rect_filled(screen, Rounding::ZERO, Color32::from_rgba_unmultiplied(0, 0, 0, (195.0 * mod_t) as u8));
            let _ = ui.interact(screen, Id::new("import_modal_bg"), Sense::click());
            ui.painter().rect_filled(
                card_rect,
                Rounding::same(12.0),
                Color32::from_rgb(9, 9, 11),
            );
            ui.painter().rect_stroke(
                card_rect,
                Rounding::same(12.0),
                Stroke::new(1.0_f32, Color32::from_rgb(39, 39, 42)),
            );
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(card_rect.shrink(24.0)), |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(tr_ui("Import from Another Clipper"))
                            .size(16.0)
                            .strong()
                            .color(Color32::from_rgb(250, 250, 250)),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (cr, cresp) =
                            ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                        if cresp.hovered() {
                            ui.painter().rect_filled(
                                cr,
                                Rounding::same(6.0),
                                Color32::from_rgb(39, 39, 42),
                            );
                        }
                        paint_icon(
                            ui.painter(),
                            cr.shrink(7.5),
                            UiIcon::Close,
                            Color32::from_rgb(161, 161, 170),
                        );
                        if cresp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            state.show_import_modal = false;
                        }
                    });
                });
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Select detected folders to copy or move into your Rewind library.")
                        .size(12.0)
                        .color(Color32::from_rgb(161, 161, 170)),
                );
                ui.add_space(16.0);
                render_external_import_body(ui, state, ac, now_secs, true);
            });
        });
}

fn render_onboarding_and_tour(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    if !state.daemon_connected {
        return;
    }
    if state.snapshot.config.onboarding_completed
        && !state.force_onboarding_preview
        && state.tour_step.is_none()
    {
        return;
    }

    let accent = ThemeAccent::from_config(&state.snapshot.config);
    let ac = accent.color();
    let screen = ctx.screen_rect();

    if let Some(tour_idx) = state.tour_step {
        let t = anim_open_progress(ctx, Id::new("tour_step_anim"), tour_idx as u64, now_secs, 0.22);
        let first_clip_rect = ctx
            .data(|d| d.get_temp::<Rect>(Id::new("tour_first_clip_rect")))
            .unwrap_or_else(|| Rect::from_center_size(screen.center(), Vec2::new(300.0, 180.0)));
        let (target_rect, title, body) = match tour_idx {
            0 => (
                Rect::from_min_max(
                    Pos2::new(screen.left() + 102.0, screen.top() + 5.0),
                    Pos2::new(
                        (screen.right() - 102.0).max(screen.left() + 260.0),
                        screen.top() + 41.0,
                    ),
                ),
                "Capture & Instant Replay",
                "Choose your capture source, replay length, and toggle Instant Replay on or off anytime.",
            ),
            1 => (
                Rect::from_min_max(
                    Pos2::new(screen.left() + 5.0, screen.top() + 54.0),
                    Pos2::new(screen.left() + 49.0, screen.top() + 236.0),
                ),
                "Games & Clip Library",
                "Browse your games on Home, filter All Clips or Favorites, and right-click any clip for quick actions.",
            ),
            2 => (
                first_clip_rect,
                "Clip Editor & Exports",
                "Click any clip to trim frame-by-frame or choose an export preset; longer clips export at reduced quality.",
            ),
            _ => (
                Rect::from_min_max(
                    Pos2::new(screen.left() + 5.0, (screen.bottom() - 54.0).max(120.0)),
                    Pos2::new(screen.left() + 49.0, (screen.bottom() - 10.0).max(164.0)),
                ),
                "Settings & Customization",
                "Configure hotkeys, 120fps quality, custom games, or replay this tour whenever you want.",
            ),
        };

        let card_w = 348.0_f32;
        let card_h = 204.0_f32;
        let card_pos = match tour_idx {
            0 => Pos2::new(
                (target_rect.center().x - card_w * 0.5)
                    .clamp(24.0, (screen.right() - card_w - 24.0).max(24.0)),
                target_rect.bottom() + 16.0 + (1.0 - t) * 10.0,
            ),
            1 => Pos2::new(
                (target_rect.right() + 18.0).min((screen.right() - card_w - 24.0).max(24.0)),
                target_rect.top() + (1.0 - t) * 10.0,
            ),
            2 => {
                if target_rect.right() + 20.0 + card_w <= screen.right() - 16.0 {
                    Pos2::new(
                        target_rect.right() + 20.0,
                        target_rect
                            .top()
                            .clamp(64.0, (screen.bottom() - card_h - 20.0).max(64.0))
                            + (1.0 - t) * 10.0,
                    )
                } else {
                    Pos2::new(
                        (target_rect.center().x - card_w * 0.5)
                            .clamp(24.0, (screen.right() - card_w - 24.0).max(24.0)),
                        (target_rect.bottom() + 16.0)
                            .min((screen.bottom() - card_h - 20.0).max(64.0))
                            + (1.0 - t) * 10.0,
                    )
                }
            }
            _ => Pos2::new(
                (target_rect.right() + 18.0).min((screen.right() - card_w - 24.0).max(24.0)),
                (target_rect.bottom() - card_h).max(24.0) + (1.0 - t) * 10.0,
            ),
        };
        let card_rect = Rect::from_min_size(card_pos, Vec2::new(card_w, card_h));

        egui::Area::new(Id::new("rewind_tour_overlay"))
            .order(Order::Tooltip)
            .fixed_pos(screen.left_top())
            .show(ctx, |ui| {
                ui.set_min_size(screen.size());
                ui.set_max_size(screen.size());
                let _ = ui.interact(screen, Id::new("tour_backdrop"), Sense::click());
                paint_tour_spotlight(ui.painter(), screen, target_rect, ac, t);

                ui.painter().rect_filled(
                    card_rect,
                    Rounding::same(18.0),
                    Color32::from_rgba_unmultiplied(20, 20, 22, (248.0 * t) as u8),
                );
                ui.painter().rect_stroke(
                    card_rect,
                    Rounding::same(18.0),
                    Stroke::new(
                        1.0_f32,
                        Color32::from_rgba_unmultiplied(255, 255, 255, (32.0 * t) as u8),
                    ),
                );

                ui.allocate_new_ui(
                    egui::UiBuilder::new().max_rect(card_rect.shrink(18.0)),
                    |ui| {
                        ui.set_opacity(t);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("{}  {} / 4", tr_ui("TOUR"), tour_idx + 1))
                                        .size(11.0)
                                        .strong()
                                        .color(ac),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let skip = ui.add(
                                        egui::Label::new(
                                            RichText::new(tr_ui("Skip")).size(12.0).color(text_muted()),
                                        )
                                        .sense(Sense::click()),
                                    );
                                    if skip.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                        state.tour_step = None;
                                        state.active_tab = NavTab::Home;
                                        if !state.snapshot.config.onboarding_completed {
                                            state.snapshot.config.onboarding_completed = true;
                                            state.push_config_update(ctx.input(|i| i.time));
                                        }
                                    }
                                });
                            });
                            ui.add_space(6.0);
                            ui.label(RichText::new(tr_ui(title)).size(16.0).strong().color(text_primary()));
                            ui.add_space(6.0);
                            ui.label(RichText::new(tr_ui(body)).size(13.0).color(text_muted()));
                            ui.add_space(16.0);
                            ui.horizontal(|ui| {
                                for i in 0..4 {
                                    let col = if i == tour_idx { ac } else { border_bright() };
                                    let w = if i == tour_idx { 16.0 } else { 6.0 };
                                    let (dr, _) =
                                        ui.allocate_exact_size(Vec2::new(w, 6.0), Sense::hover());
                                    ui.painter().rect_filled(dr, Rounding::same(3.0), col);
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let next_lbl = if tour_idx == 3 { "Get Started" } else { "Next" };
                                    if onboarding_pill(ui, next_lbl, true, ac) {
                                        if tour_idx >= 3 {
                                            state.tour_step = None;
                                            state.active_tab = NavTab::Home;
                                            if !state.snapshot.config.onboarding_completed {
                                                state.snapshot.config.onboarding_completed = true;
                                                state.push_config_update(ctx.input(|i| i.time));
                                            }
                                        } else {
                                            let next = tour_idx + 1;
                                            state.tour_step = Some(next);
                                            state.active_tab = match next {
                                                1 | 2 => NavTab::AllClips,
                                                3 => NavTab::Settings,
                                                _ => NavTab::Home,
                                            };
                                        }
                                    }
                                    if tour_idx > 0 {
                                        ui.add_space(6.0);
                                        if onboarding_pill(ui, "Back", false, ac) {
                                            let prev = tour_idx - 1;
                                            state.tour_step = Some(prev);
                                            state.active_tab = match prev {
                                                1 | 2 => NavTab::AllClips,
                                                3 => NavTab::Settings,
                                                _ => NavTab::Home,
                                            };
                                        }
                                    }
                                });
                            });
                        });
                    },
                );
            });
        return;
    }

    let step = state.onboarding_step.min(3);
    let t = anim_open_progress(
        ctx,
        Id::new("onboarding_modal_open"),
        1,
        now_secs,
        0.22,
    );
    let (prev_step, step_t, raw_step, slide_dir, need_repaint) = ctx.data_mut(|d| {
        let entry = d.get_temp_mut_or_insert_with(
            Id::new("onboarding_step_slide"),
            || (step, step, now_secs - 1.0, 1.0_f32),
        );
        if entry.0 != step {
            let dir = if step > entry.0 { 1.0_f32 } else { -1.0_f32 };
            *entry = (step, entry.0, now_secs, dir);
        }
        let raw = ((now_secs - entry.2) as f32 / 0.26).clamp(0.0, 1.0);
        let inv = 1.0 - raw;
        let ease = 1.0 - inv * inv * inv * inv;
        (entry.1, ease, raw, entry.3, raw < 1.0)
    });
    if need_repaint {
        ctx.request_repaint();
    }
    let in_dx = slide_dir * (1.0 - step_t) * 22.0;
    let in_alpha = (raw_step * 1.4).clamp(0.0, 1.0);
    let out_dx = -slide_dir * step_t * 22.0;
    let out_alpha = (1.0 - raw_step * 1.9).clamp(0.0, 1.0);
    let card_w = 488.0_f32.min(screen.width() - 48.0);
    let target_h = match step {
        0..=2 => 554.0_f32,
        _ => 420.0_f32,
    };
    let card_h = ctx.animate_value_with_time(Id::new("onboarding_card_h"), target_h, 0.24);
    let card_center = screen.center() + Vec2::new(0.0, (1.0 - t) * 10.0);
    let card_rect = Rect::from_center_size(card_center, Vec2::new(card_w, card_h));

    egui::Area::new(Id::new("rewind_onboarding_modal"))
        .order(Order::Tooltip)
        .fixed_pos(screen.left_top())
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            let _ = ui.interact(screen, Id::new("onboard_backdrop"), Sense::click());
            ui.painter().rect_filled(
                screen,
                Rounding::ZERO,
                Color32::from_rgba_unmultiplied(6, 7, 10, (218.0 * t) as u8),
            );
            let modal_shadow = Shadow {
                offset: Vec2::new(0.0, 22.0),
                blur: 54.0,
                spread: 4.0,
                color: Color32::from_rgba_unmultiplied(0, 0, 0, (210.0 * t) as u8),
            };
            ui.painter()
                .add(modal_shadow.as_shape(card_rect, Rounding::same(14.0)));
            ui.painter().rect_filled(
                card_rect,
                Rounding::same(14.0),
                Color32::from_rgba_unmultiplied(15, 16, 20, (252.0 * t) as u8),
            );
            let glow_h = 110.0_f32;
            let glow_rect = Rect::from_min_max(
                card_rect.left_top(),
                Pos2::new(card_rect.right(), card_rect.top() + glow_h),
            );
            let mut glow_mesh = egui::Mesh::default();
            let g_top = Color32::from_rgba_unmultiplied(ac.r(), ac.g(), ac.b(), (30.0 * t) as u8);
            let g_bot = Color32::TRANSPARENT;
            glow_mesh.colored_vertex(glow_rect.left_top(), g_top);
            glow_mesh.colored_vertex(glow_rect.right_top(), g_top);
            glow_mesh.colored_vertex(glow_rect.right_bottom(), g_bot);
            glow_mesh.colored_vertex(glow_rect.left_bottom(), g_bot);
            glow_mesh.add_triangle(0, 1, 2);
            glow_mesh.add_triangle(0, 2, 3);
            ui.painter()
                .with_clip_rect(card_rect.shrink(1.0))
                .add(Shape::mesh(glow_mesh));
            ui.painter().rect_stroke(
                card_rect,
                Rounding::same(14.0),
                Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(255, 255, 255, (28.0 * t) as u8),
                ),
            );

            let inner_rect = card_rect.shrink(26.0);
            ui.allocate_new_ui(
                egui::UiBuilder::new().max_rect(inner_rect),
                |ui| {
                    ui.set_opacity(t);
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            for i in 0..4 {
                                let w = ctx.animate_value_with_time(
                                    Id::new(("ob_prog_w", i)),
                                    if i == step { 24.0 } else { 8.0 },
                                    0.22,
                                );
                                let pt = ctx.animate_bool_with_time(
                                    Id::new(("ob_prog_on", i)),
                                    i == step,
                                    0.20,
                                );
                                let col = Color32::from_rgb(
                                    (48.0 + (ac.r() as f32 - 48.0) * pt) as u8,
                                    (50.0 + (ac.g() as f32 - 50.0) * pt) as u8,
                                    (58.0 + (ac.b() as f32 - 58.0) * pt) as u8,
                                );
                                let (dr, _) =
                                    ui.allocate_exact_size(Vec2::new(w, 4.0), Sense::hover());
                                ui.painter().rect_filled(dr, Rounding::same(2.0), col);
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let skip = ui.add(
                                    egui::Label::new(
                                        RichText::new(tr_ui("Skip Setup")).size(12.0).color(text_dim()),
                                    )
                                    .sense(Sense::click()),
                                );
                                if skip.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    state.rebind_target = RebindTarget::None;
                                    state.force_onboarding_preview = false;
                                    state.snapshot.config.onboarding_completed = true;
                                    state.push_config_update(now_secs);
                                }
                                ui.add_space(10.0);
                                let lang_code = match state.snapshot.config.language {
                                    rewind::config::AppLanguage::English => "EN",
                                    rewind::config::AppLanguage::Deutsch => "DE",
                                    rewind::config::AppLanguage::Greek => "EL",
                                };
                                let lang_resp = ui.add(
                                    egui::Label::new(
                                        RichText::new(lang_code).size(11.0).strong().color(text_muted()),
                                    )
                                    .sense(Sense::click()),
                                );
                                if lang_resp
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(state.snapshot.config.language.label())
                                    .clicked()
                                {
                                    let idx = rewind::config::AppLanguage::ALL
                                        .iter()
                                        .position(|l| *l == state.snapshot.config.language)
                                        .unwrap_or(0);
                                    state.snapshot.config.language = rewind::config::AppLanguage::ALL
                                        [(idx + 1) % rewind::config::AppLanguage::ALL.len()];
                                    state.push_config_update(now_secs);
                                }
                            });
                        });
                        ui.add_space(14.0);

                        let body_top = ui.cursor().top();
                        let body_bot = (inner_rect.bottom() - 44.0).max(body_top + 40.0);
                        let body_clip = Rect::from_min_max(
                            Pos2::new(card_rect.left() + 2.0, body_top),
                            Pos2::new(card_rect.right() - 2.0, body_bot),
                        );
                        let body_base = Rect::from_min_max(
                            Pos2::new(inner_rect.left(), body_top),
                            Pos2::new(inner_rect.right(), body_bot),
                        );
                        if need_repaint && prev_step != step && out_alpha > 0.01 {
                            ui.allocate_new_ui(
                                egui::UiBuilder::new().max_rect(body_base.translate(Vec2::new(out_dx, 0.0))),
                                |ui| {
                                    ui.set_clip_rect(body_clip);
                                    ui.set_opacity(t * out_alpha);
                                    ui.disable();
                                    render_onboarding_step_body(ui, ctx, state, prev_step, ac, now_secs);
                                },
                            );
                        }
                        ui.allocate_new_ui(
                            egui::UiBuilder::new().max_rect(body_base.translate(Vec2::new(in_dx, 0.0))),
                            |ui| {
                                ui.set_clip_rect(body_clip);
                                ui.set_opacity(t * in_alpha);
                                render_onboarding_step_body(ui, ctx, state, step, ac, now_secs);
                            },
                        );

                        ui.with_layout(Layout::bottom_up(Align::RIGHT), |ui| {
                            ui.horizontal(|ui| {
                                if step == 0 {
                                    if onboarding_pill(ui, "Continue", true, ac) {
                                        state.rebind_target = RebindTarget::None;
                                        state.onboarding_step = 1;
                                    }
                                } else if step == 1 || step == 2 {
                                    if onboarding_pill(ui, "Continue", true, ac) {
                                        state.rebind_target = RebindTarget::None;
                                        state.onboarding_step = step + 1;
                                    }
                                    ui.add_space(8.0);
                                    if onboarding_pill(ui, "Back", false, ac) {
                                        state.rebind_target = RebindTarget::None;
                                        state.onboarding_step = step - 1;
                                    }
                                } else {
                                    if onboarding_pill(ui, "Start Quick Tour", true, ac) {
                                        state.rebind_target = RebindTarget::None;
                                        state.force_onboarding_preview = false;
                                        state.snapshot.config.onboarding_completed = true;
                                        state.push_config_update(ctx.input(|i| i.time));
                                        state.tour_step = Some(0);
                                        state.active_tab = NavTab::Home;
                                    }
                                    ui.add_space(8.0);
                                    if onboarding_pill(ui, "Back", false, ac) {
                                        state.rebind_target = RebindTarget::None;
                                        state.onboarding_step = 2;
                                    }
                                }
                            });
                        });
                    });
                },
            );
        });
}

fn render_onboarding_step_body(
    ui: &mut Ui,
    ctx: &egui::Context,
    state: &mut RewindUiState,
    step: usize,
    ac: Color32,
    now_secs: f64,
) {
                                match step {
                            0 => {
                                let logo_key = Id::new("ob_logo_tex_entry");
                                let cached_logo =
                                    ctx.data(|d| d.get_temp::<(Color32, egui::TextureHandle)>(logo_key));
                                let logo_tex = match cached_logo {
                                    Some((prev_col, h)) if prev_col == ac => h,
                                    _ => {
                                        let rgba = rewind::app_icon::render_icon_rgba(ac, 96);
                                        let h = ctx.load_texture(
                                            "ob_logo_tex",
                                            egui::ColorImage::from_rgba_unmultiplied([96, 96], &rgba),
                                            TextureOptions::LINEAR,
                                        );
                                        ctx.data_mut(|d| {
                                            d.insert_temp(logo_key, (ac, h.clone()));
                                        });
                                        h
                                    }
                                };
                                let hk_disp = rewind::win_ffi::hotkey_display_label(
                                    &state.snapshot.config.hotkey_save_clip,
                                );
                                ui.horizontal(|ui| {
                                    let (lr, _) =
                                        ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                                    ui.painter().circle_filled(
                                        lr.center(),
                                        20.0,
                                        Color32::from_rgba_unmultiplied(ac.r(), ac.g(), ac.b(), 34),
                                    );
                                    ui.painter().image(
                                        logo_tex.id(),
                                        lr,
                                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                        Color32::WHITE,
                                    );
                                    ui.add_space(8.0);
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(tr_ui("Never miss the clip."))
                                                .size(21.0)
                                                .strong()
                                                .color(text_primary()),
                                        );
                                        ui.add_space(2.0);
                                        ui.label(
                                            RichText::new(format!(
                                                "{} {hk_disp} {}",
                                                tr_ui("Zero bloat. Zero accounts. Hit"),
                                                tr_ui("when something crazy happens."),
                                            ))
                                            .size(12.0)
                                            .color(text_muted()),
                                        );
                                    });
                                });
                                ui.add_space(12.0);
                                let hw = state.snapshot.hardware.clone();
                                let pulse = ((now_secs * 2.8).sin() * 0.5 + 0.5) as f32;
                                ctx.request_repaint_after(std::time::Duration::from_millis(60));
                                egui::Frame::none()
                                    .fill(Color32::from_rgb(22, 23, 28))
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                                    ))
                                    .rounding(Rounding::same(10.0))
                                    .inner_margin(Margin::symmetric(14.0, 10.0))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        let status_c = replay_status_color();
                                        ui.vertical(|ui| {
                                            ui.horizontal(|ui| {
                                                let (dot_r, _) =
                                                    ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                                                ui.painter().circle_filled(
                                                    dot_r.center(),
                                                    5.5 + pulse * 1.6,
                                                    Color32::from_rgba_unmultiplied(
                                                        status_c.r(),
                                                        status_c.g(),
                                                        status_c.b(),
                                                        (45.0 + pulse * 45.0) as u8,
                                                    ),
                                                );
                                                ui.painter().circle_filled(
                                                    dot_r.center(),
                                                    3.6,
                                                    status_c,
                                                );
                                                ui.label(
                                                    RichText::new(truncate_text(&hw.gpu_name, 26))
                                                        .size(12.5)
                                                        .strong()
                                                        .color(text_primary()),
                                                );
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    let enc_txt = format!("{}  •  {}", hw.encoder_backend, tr_ui("READY"));
                                                    let enc_w = ui
                                                        .painter()
                                                        .layout_no_wrap(
                                                            enc_txt.clone(),
                                                            FontId::proportional(10.0),
                                                            status_c,
                                                        )
                                                        .size()
                                                        .x
                                                        + 14.0;
                                                    let (er, _) = ui.allocate_exact_size(
                                                        Vec2::new(enc_w, 20.0),
                                                        Sense::hover(),
                                                    );
                                                    ui.painter().rect_filled(
                                                        er,
                                                        Rounding::same(5.0),
                                                        if is_medal_theme() {
                                                            icon_box_bg()
                                                        } else {
                                                            Color32::from_rgba_unmultiplied(16, 185, 129, 26)
                                                        },
                                                    );
                                                    ui.painter().rect_stroke(
                                                        er,
                                                        Rounding::same(5.0),
                                                        Stroke::new(
                                                            1.0_f32,
                                                            if is_medal_theme() {
                                                                border_bright()
                                                            } else {
                                                                Color32::from_rgb(30, 96, 72)
                                                            },
                                                        ),
                                                    );
                                                    ui.painter().text(
                                                        er.center(),
                                                        egui::Align2::CENTER_CENTER,
                                                        enc_txt,
                                                        FontId::proportional(10.0),
                                                        if is_medal_theme() {
                                                            text_primary()
                                                        } else {
                                                            Color32::from_rgb(167, 243, 208)
                                                        },
                                                    );
                                                });
                                            });
                                            ui.add_space(7.0);
                                            let (div_r, _) = ui.allocate_exact_size(
                                                Vec2::new(ui.available_width(), 1.0),
                                                Sense::hover(),
                                            );
                                            ui.painter().rect_filled(
                                                div_r,
                                                Rounding::ZERO,
                                                Color32::from_rgba_unmultiplied(255, 255, 255, 14),
                                            );
                                            ui.add_space(7.0);
                                            ui.horizontal(|ui| {
                                                let mic_on = state.snapshot.config.mic_enabled;
                                                let mic_col = if mic_on {
                                                    status_c
                                                } else if is_medal_theme() {
                                                    text_muted()
                                                } else {
                                                    Color32::from_rgb(248, 113, 113)
                                                };
                                                let (ic_r, _) = ui.allocate_exact_size(
                                                    Vec2::splat(15.0),
                                                    Sense::hover(),
                                                );
                                                paint_icon(ui.painter(), ic_r, UiIcon::Mic, mic_col);
                                                if !mic_on {
                                                    ui.painter().line_segment(
                                                        [
                                                            Pos2::new(ic_r.left() + 1.5, ic_r.bottom() - 1.5),
                                                            Pos2::new(ic_r.right() - 1.5, ic_r.top() + 1.5),
                                                        ],
                                                        Stroke::new(1.4_f32, mic_col),
                                                    );
                                                }
                                                ui.add_space(2.0);
                                                ui.label(
                                                    RichText::new(tr_ui(if mic_on {
                                                        "Mic On"
                                                    } else {
                                                        "Mic Muted"
                                                    }))
                                                    .size(12.5)
                                                    .strong()
                                                    .color(text_primary()),
                                                );
                                                let devs = &state.snapshot.audio_inputs;
                                                let dev_lbl = truncate_text(&state.snapshot.config.mic_device, 24);
                                                if devs.len() > 1 {
                                                    let dev_resp = ui.add(
                                                        egui::Label::new(
                                                            RichText::new(format!("•  {dev_lbl}  ▾"))
                                                                .size(11.5)
                                                                .color(text_muted()),
                                                        )
                                                        .sense(Sense::click()),
                                                    );
                                                    if dev_resp
                                                        .on_hover_cursor(CursorIcon::PointingHand)
                                                        .on_hover_text(tr_ui("Click to switch microphone"))
                                                        .clicked()
                                                    {
                                                        let cur = devs
                                                            .iter()
                                                            .position(|d| *d == state.snapshot.config.mic_device)
                                                            .unwrap_or(0);
                                                        state.snapshot.config.mic_device =
                                                            devs[(cur + 1) % devs.len()].clone();
                                                        state.push_config_update(now_secs);
                                                    }
                                                } else {
                                                    ui.label(
                                                        RichText::new(format!("•  {dev_lbl}"))
                                                            .size(11.5)
                                                            .color(text_muted()),
                                                    );
                                                }
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    let mut mic_val = state.snapshot.config.mic_enabled;
                                                    if toggle_switch(ui, "ob_mic_toggle", &mut mic_val, ac) {
                                                        state.snapshot.config.mic_enabled = mic_val;
                                                        state.dispatch_ipc(
                                                            IpcRequest::SetMicEnabled(mic_val),
                                                            now_secs,
                                                        );
                                                    }
                                                });
                                            });
                                        });
                                    });

                                ui.add_space(12.0);
                                ui.label(
                                    RichText::new(tr_ui("Capture Preset"))
                                        .size(12.5)
                                        .strong()
                                        .color(text_primary()),
                                );
                                ui.add_space(6.0);
                                let preset_gap = 8.0_f32;
                                let preset_w = ((ui.available_width() - preset_gap * 3.0) / 4.0).max(80.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = preset_gap;
                                    for (title, sub, res, fps, mbps, qp) in [
                                        ("Lite", "720p · 60", Resolution::P720, FrameRate::Fps60, 20, 22),
                                        ("Balanced", "1080p · 60", Resolution::P1080, FrameRate::Fps60, 40, 19),
                                        ("High", "1440p · 60", Resolution::P1440, FrameRate::Fps60, 55, 18),
                                        ("Max", "Native · 120", Resolution::Native, FrameRate::Fps120, 60, 16),
                                    ] {
                                        let sel = state.snapshot.config.resolution == res
                                            && state.snapshot.config.fps == fps;
                                        let (pr, presp) = ui.allocate_exact_size(
                                            Vec2::new(preset_w, 46.0),
                                            Sense::click(),
                                        );
                                        let fill = if sel {
                                            ac
                                        } else if presp.hovered() {
                                            Color32::from_rgb(32, 34, 41)
                                        } else {
                                            Color32::from_rgb(22, 23, 28)
                                        };
                                        ui.painter().rect_filled(pr, Rounding::same(8.0), fill);
                                        if !sel {
                                            ui.painter().rect_stroke(
                                                pr,
                                                Rounding::same(8.0),
                                                Stroke::new(
                                                    1.0_f32,
                                                    Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                                                ),
                                            );
                                        }
                                        let fg = if sel { contrasting_fg(ac) } else { text_primary() };
                                        let sub_fg = if sel {
                                            contrasting_fg(ac).gamma_multiply(0.82)
                                        } else {
                                            text_muted()
                                        };
                                        ui.painter().text(
                                            Pos2::new(pr.center().x, pr.top() + 16.0),
                                            egui::Align2::CENTER_CENTER,
                                            tr_ui(title),
                                            FontId::proportional(12.0),
                                            fg,
                                        );
                                        ui.painter().text(
                                            Pos2::new(pr.center().x, pr.top() + 33.0),
                                            egui::Align2::CENTER_CENTER,
                                            sub,
                                            FontId::proportional(10.5),
                                            sub_fg,
                                        );
                                        if presp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                            state.snapshot.config.resolution = res;
                                            state.snapshot.config.fps = fps;
                                            state.snapshot.config.bitrate_mbps = mbps;
                                            state.snapshot.config.cqp_qp = qp;
                                            state.push_config_update(now_secs);
                                        }
                                    }
                                });

                                ui.add_space(12.0);
                                ui.label(
                                    RichText::new(tr_ui("Default Replay Clip Length"))
                                        .size(12.5)
                                        .strong()
                                        .color(text_primary()),
                                );
                                ui.add_space(6.0);
                                let len_gap = 8.0_f32;
                                let len_w = ((ui.available_width() - len_gap * 2.0) / 3.0).max(80.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = len_gap;
                                    for (cl, lbl) in [
                                        (ClipLength::Sec30, "30 seconds"),
                                        (ClipLength::Min1, "1 minute"),
                                        (ClipLength::Min2, "2 minutes"),
                                    ] {
                                        if onboarding_seg_btn(
                                            ui,
                                            len_w,
                                            32.0,
                                            lbl,
                                            state.snapshot.config.clip_length == cl,
                                            ac,
                                        ) {
                                            state.snapshot.config.clip_length = cl;
                                            state.push_config_update(now_secs);
                                        }
                                    }
                                });

                                ui.add_space(14.0);
                                egui::Frame::none()
                                    .fill(Color32::from_rgb(22, 23, 28))
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                                    ))
                                    .rounding(Rounding::same(10.0))
                                    .inner_margin(Margin::symmetric(14.0, 10.0))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.vertical(|ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(tr_ui("Start Rewind with Windows"))
                                                        .size(12.5)
                                                        .strong()
                                                        .color(text_primary()),
                                                );
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    if toggle_switch(
                                                        ui,
                                                        "ob_autostart",
                                                        &mut state.snapshot.config.start_with_windows,
                                                        ac,
                                                    ) {
                                                        state.push_config_update(now_secs);
                                                    }
                                                });
                                            });
                                            ui.add_space(7.0);
                                            let (div_r, _) = ui.allocate_exact_size(
                                                Vec2::new(ui.available_width(), 1.0),
                                                Sense::hover(),
                                            );
                                            ui.painter().rect_filled(
                                                div_r,
                                                Rounding::ZERO,
                                                Color32::from_rgba_unmultiplied(255, 255, 255, 14),
                                            );
                                            ui.add_space(7.0);
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(tr_ui("Clips Folder"))
                                                        .size(12.0)
                                                        .strong()
                                                        .color(text_primary()),
                                                );
                                                ui.label(
                                                    RichText::new(truncate_text(
                                                        &state.snapshot.config.clips_folder,
                                                        28,
                                                    ))
                                                    .size(11.5)
                                                    .color(text_muted()),
                                                );
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    let browse_lbl = tr_ui("Browse");
                                                    let bw = (ui
                                                        .painter()
                                                        .layout_no_wrap(
                                                            browse_lbl.to_owned(),
                                                            FontId::proportional(11.0),
                                                            text_primary(),
                                                        )
                                                        .size()
                                                        .x
                                                        + 18.0)
                                                        .max(60.0);
                                                    let (br, bresp) = ui.allocate_exact_size(
                                                        Vec2::new(bw, 24.0),
                                                        Sense::click(),
                                                    );
                                                    ui.painter().rect_filled(
                                                        br,
                                                        Rounding::same(6.0),
                                                        if bresp.hovered() {
                                                            Color32::from_rgb(38, 40, 48)
                                                        } else {
                                                            Color32::from_rgb(28, 30, 36)
                                                        },
                                                    );
                                                    ui.painter().rect_stroke(
                                                        br,
                                                        Rounding::same(6.0),
                                                        Stroke::new(
                                                            1.0_f32,
                                                            Color32::from_rgba_unmultiplied(255, 255, 255, 24),
                                                        ),
                                                    );
                                                    ui.painter().text(
                                                        br.center(),
                                                        egui::Align2::CENTER_CENTER,
                                                        browse_lbl,
                                                        FontId::proportional(11.0),
                                                        text_primary(),
                                                    );
                                                    if bresp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                        state.dispatch_ipc(IpcRequest::PickFolder, now_secs);
                                                    }
                                                });
                                            });
                                        });
                                    });
                            }
                            1 => {
                                ui.label(
                                    RichText::new(tr_ui("Your shortcuts, your way."))
                                        .size(21.0)
                                        .strong()
                                        .color(text_primary()),
                                );
                                ui.add_space(3.0);
                                ui.label(
                                    RichText::new(tr_ui(
                                        "Pick a preset or click any keycap to rebind. Press Esc to disable.",
                                    ))
                                    .size(12.0)
                                    .color(text_muted()),
                                );
                                ui.add_space(12.0);

                                let p_gap = 8.0_f32;
                                let p_w = ((ui.available_width() - p_gap * 2.0) / 3.0).max(90.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = p_gap;
                                    for (lbl, clip, mic, bm, rec) in [
                                        ("Rewind Default", "F8", "Ctrl+M", "F9", "F10"),
                                        ("ShadowPlay", "Alt+F10", "Alt+M", "Alt+F8", "Alt+F9"),
                                        ("Medal", "F8", "F6", "None", "F7"),
                                    ] {
                                        let sel = state.snapshot.config.hotkey_save_clip == clip
                                            && state.snapshot.config.hotkey_toggle_mic == mic
                                            && state.snapshot.config.hotkey_add_bookmark == bm
                                            && state.snapshot.config.hotkey_toggle_recording == rec;
                                        if onboarding_seg_btn(ui, p_w, 30.0, lbl, sel, ac) {
                                            state.snapshot.config.hotkey_save_clip = clip.to_owned();
                                            state.snapshot.config.hotkey_toggle_mic = mic.to_owned();
                                            state.snapshot.config.hotkey_add_bookmark = bm.to_owned();
                                            state.snapshot.config.hotkey_toggle_recording = rec.to_owned();
                                            state.rebind_target = RebindTarget::None;
                                            state.push_config_update(now_secs);
                                        }
                                    }
                                });

                                ui.add_space(12.0);
                                egui::Frame::none()
                                    .fill(Color32::from_rgb(22, 23, 28))
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                                    ))
                                    .rounding(Rounding::same(10.0))
                                    .inner_margin(Margin::symmetric(14.0, 10.0))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.vertical(|ui| {
                                            hotkey_row(
                                                ui,
                                                "Save Clip",
                                                "Save instant replay immediately",
                                                &state.snapshot.config.hotkey_save_clip,
                                                state.rebind_target == RebindTarget::SaveClip,
                                                ac,
                                                || state.rebind_target = RebindTarget::SaveClip,
                                            );
                                            settings_divider(ui);
                                            hotkey_row(
                                                ui,
                                                "Toggle Microphone",
                                                "Mute or unmute mic globally",
                                                &state.snapshot.config.hotkey_toggle_mic,
                                                state.rebind_target == RebindTarget::ToggleMic,
                                                ac,
                                                || state.rebind_target = RebindTarget::ToggleMic,
                                            );
                                            settings_divider(ui);
                                            hotkey_row(
                                                ui,
                                                "Add Bookmark",
                                                "Mark a highlight in the active buffer",
                                                &state.snapshot.config.hotkey_add_bookmark,
                                                state.rebind_target == RebindTarget::AddBookmark,
                                                ac,
                                                || state.rebind_target = RebindTarget::AddBookmark,
                                            );
                                            settings_divider(ui);
                                            hotkey_row(
                                                ui,
                                                "Toggle Recording",
                                                "Start or stop manual recording",
                                                &state.snapshot.config.hotkey_toggle_recording,
                                                state.rebind_target == RebindTarget::ToggleRecording,
                                                ac,
                                                || state.rebind_target = RebindTarget::ToggleRecording,
                                            );
                                            settings_divider(ui);
                                            hotkey_row(
                                                ui,
                                                "Toggle Instant Replay",
                                                "Turn instant replay buffer on or off",
                                                &state.snapshot.config.hotkey_toggle_replay,
                                                state.rebind_target == RebindTarget::ToggleReplay,
                                                ac,
                                                || state.rebind_target = RebindTarget::ToggleReplay,
                                            );
                                        });
                                    });
                            }
                            2 => {
                                let mut cfg_changed = false;
                                ui.label(
                                    RichText::new(tr_ui("Make it yours."))
                                        .size(21.0)
                                        .strong()
                                        .color(text_primary()),
                                );
                                ui.add_space(3.0);
                                ui.label(
                                    RichText::new(tr_ui(
                                        "Drop in a wallpaper, match your accent, or keep it stealth dark.",
                                    ))
                                    .size(12.0)
                                    .color(text_muted()),
                                );
                                ui.add_space(14.0);

                                let bg_path = state.snapshot.config.background_image_path.clone();
                                let has_bg = !bg_path.trim().is_empty();
                                if !has_bg && state.snapshot.config.auto_adjust_palette {
                                    state.snapshot.config.auto_adjust_palette = false;
                                    cfg_changed = true;
                                }

                                let banner_w = ui.available_width();
                                let banner_h = 98.0_f32;
                                let (banner_rect, _) = ui.allocate_exact_size(
                                    Vec2::new(banner_w, banner_h),
                                    Sense::hover(),
                                );
                                ui.painter().rect_filled(
                                    banner_rect,
                                    Rounding::same(10.0),
                                    Color32::from_rgb(18, 19, 24),
                                );
                                if let Some(bg_tex) = state.bg_texture.as_ref() {
                                    let tex_sz = bg_tex.size_vec2();
                                    let tex_aspect = (tex_sz.x / tex_sz.y.max(1.0)).max(0.01);
                                    let rect_aspect =
                                        (banner_rect.width() / banner_rect.height().max(1.0)).max(0.01);
                                    let uv = if tex_aspect > rect_aspect {
                                        let keep = rect_aspect / tex_aspect;
                                        let pad = (1.0 - keep) * 0.5;
                                        Rect::from_min_max(Pos2::new(pad, 0.0), Pos2::new(1.0 - pad, 1.0))
                                    } else {
                                        let keep = tex_aspect / rect_aspect;
                                        let pad = (1.0 - keep) * 0.5;
                                        Rect::from_min_max(Pos2::new(0.0, pad), Pos2::new(1.0, 1.0 - pad))
                                    };
                                    let br = ((state.snapshot.config.background_brightness as f32 / 100.0)
                                        .clamp(0.18, 1.0)
                                        * 255.0) as u8;
                                    egui::Image::from_texture((bg_tex.id(), tex_sz))
                                        .rounding(Rounding::same(10.0))
                                        .uv(uv)
                                        .tint(Color32::from_rgb(br, br, br))
                                        .paint_at(ui, banner_rect);
                                    let mut scrim = egui::Mesh::default();
                                    let s_top = Color32::from_rgba_unmultiplied(8, 9, 12, 24);
                                    let s_bot = Color32::from_rgba_unmultiplied(8, 9, 12, 185);
                                    scrim.colored_vertex(banner_rect.left_top(), s_top);
                                    scrim.colored_vertex(banner_rect.right_top(), s_top);
                                    scrim.colored_vertex(banner_rect.right_bottom(), s_bot);
                                    scrim.colored_vertex(banner_rect.left_bottom(), s_bot);
                                    scrim.add_triangle(0, 1, 2);
                                    scrim.add_triangle(0, 2, 3);
                                    ui.painter()
                                        .with_clip_rect(banner_rect.shrink(1.0))
                                        .add(Shape::mesh(scrim));
                                } else {
                                    let mut empty_glow = egui::Mesh::default();
                                    let g0 = Color32::from_rgba_unmultiplied(ac.r(), ac.g(), ac.b(), 36);
                                    let g1 = Color32::TRANSPARENT;
                                    empty_glow.colored_vertex(banner_rect.left_top(), g0);
                                    empty_glow.colored_vertex(banner_rect.right_top(), g1);
                                    empty_glow.colored_vertex(banner_rect.right_bottom(), g1);
                                    empty_glow.colored_vertex(banner_rect.left_bottom(), g1);
                                    empty_glow.add_triangle(0, 1, 2);
                                    empty_glow.add_triangle(0, 2, 3);
                                    ui.painter()
                                        .with_clip_rect(banner_rect.shrink(1.0))
                                        .add(Shape::mesh(empty_glow));
                                    ui.painter().text(
                                        banner_rect.center() - Vec2::new(0.0, 10.0),
                                        egui::Align2::CENTER_CENTER,
                                        tr_ui("No background image"),
                                        FontId::proportional(12.5),
                                        text_muted(),
                                    );
                                }
                                ui.painter().rect_stroke(
                                    banner_rect,
                                    Rounding::same(10.0),
                                    Stroke::new(
                                        1.0_f32,
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 24),
                                    ),
                                );

                                let hk_disp = rewind::win_ffi::hotkey_display_label(
                                    &state.snapshot.config.hotkey_save_clip,
                                );
                                let chip_txt = format!("{hk_disp}  •  {}", tr_ui("Clip"));
                                let chip_w = ui
                                    .painter()
                                    .layout_no_wrap(chip_txt.clone(), FontId::proportional(10.5), text_primary())
                                    .size()
                                    .x
                                    + 16.0;
                                let chip_r = Rect::from_min_size(
                                    banner_rect.left_top() + Vec2::new(10.0, 10.0),
                                    Vec2::new(chip_w, 22.0),
                                );
                                ui.painter().rect_filled(chip_r, Rounding::same(6.0), ac);
                                ui.painter().text(
                                    chip_r.center(),
                                    egui::Align2::CENTER_CENTER,
                                    chip_txt,
                                    FontId::proportional(10.5),
                                    contrasting_fg(ac),
                                );

                                let live_txt = tr_ui("Replay On");
                                let live_tw = ui
                                    .painter()
                                    .layout_no_wrap(live_txt.to_owned(), FontId::proportional(10.0), text_primary())
                                    .size()
                                    .x;
                                let live_w = (live_tw + 26.0).max(74.0);
                                let live_r = Rect::from_min_size(
                                    Pos2::new(banner_rect.right() - live_w - 10.0, banner_rect.top() + 10.0),
                                    Vec2::new(live_w, 22.0),
                                );
                                ui.painter().rect_filled(
                                    live_r,
                                    Rounding::same(6.0),
                                    Color32::from_rgba_unmultiplied(12, 14, 18, 200),
                                );
                                ui.painter().rect_stroke(
                                    live_r,
                                    Rounding::same(6.0),
                                    Stroke::new(
                                        1.0_f32,
                                        if is_medal_theme() {
                                            border_bright()
                                        } else {
                                            Color32::from_rgb(30, 96, 72)
                                        },
                                    ),
                                );
                                ui.painter().circle_filled(
                                    Pos2::new(live_r.left() + 11.0, live_r.center().y),
                                    3.2,
                                    replay_status_color(),
                                );
                                ui.painter().text(
                                    Pos2::new(live_r.left() + 20.0, live_r.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    live_txt,
                                    FontId::proportional(10.0),
                                    if is_medal_theme() {
                                        text_primary()
                                    } else {
                                        Color32::from_rgb(167, 243, 208)
                                    },
                                );

                                let btn_area = Rect::from_min_max(
                                    Pos2::new(banner_rect.left() + 10.0, banner_rect.bottom() - 36.0),
                                    Pos2::new(banner_rect.right() - 10.0, banner_rect.bottom() - 8.0),
                                );
                                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(btn_area), |ui| {
                                    ui.horizontal(|ui| {
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            let (b_rect, b_resp) = ui.allocate_exact_size(
                                                Vec2::new(112.0, 26.0),
                                                Sense::click(),
                                            );
                                            ui.painter().rect_filled(
                                                b_rect,
                                                Rounding::same(6.0),
                                                if b_resp.hovered() {
                                                    Color32::from_rgba_unmultiplied(46, 46, 48, 238)
                                                } else {
                                                    Color32::from_rgba_unmultiplied(28, 28, 30, 226)
                                                },
                                            );
                                            ui.painter().rect_stroke(
                                                b_rect,
                                                Rounding::same(6.0),
                                                Stroke::new(
                                                    1.0_f32,
                                                    Color32::from_rgba_unmultiplied(255, 255, 255, 36),
                                                ),
                                            );
                                            ui.painter().text(
                                                b_rect.center(),
                                                egui::Align2::CENTER_CENTER,
                                                tr_ui("Choose Image..."),
                                                FontId::proportional(11.5),
                                                text_primary(),
                                            );
                                            if b_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                if let Some(chosen) = pick_image_file_dialog() {
                                                    state.start_theme_reveal(
                                                        b_rect.center(),
                                                        now_secs,
                                                        ac,
                                                        state.snapshot.config.background_brightness,
                                                    );
                                                    state.snapshot.config.background_image_path = chosen;
                                                    state.bg_cache_key = None;
                                                    if let Some(rgb) = state.ensure_background_loaded(ui.ctx()) {
                                                        if state.snapshot.config.auto_adjust_palette {
                                                            state.snapshot.config.set_theme_accent_rgb(Some(rgb));
                                                        }
                                                    }
                                                    cfg_changed = true;
                                                }
                                            }
                                            if has_bg {
                                                ui.add_space(6.0);
                                                let (r_rect, r_resp) = ui.allocate_exact_size(
                                                    Vec2::new(54.0, 26.0),
                                                    Sense::click(),
                                                );
                                                ui.painter().rect_filled(
                                                    r_rect,
                                                    Rounding::same(6.0),
                                                    if r_resp.hovered() {
                                                        Color32::from_rgba_unmultiplied(46, 46, 48, 238)
                                                    } else {
                                                        Color32::from_rgba_unmultiplied(28, 28, 30, 210)
                                                    },
                                                );
                                                ui.painter().rect_stroke(
                                                    r_rect,
                                                    Rounding::same(6.0),
                                                    Stroke::new(
                                                        1.0_f32,
                                                        Color32::from_rgba_unmultiplied(255, 255, 255, 28),
                                                    ),
                                                );
                                                ui.painter().text(
                                                    r_rect.center(),
                                                    egui::Align2::CENTER_CENTER,
                                                    tr_ui("Reset"),
                                                    FontId::proportional(11.5),
                                                    text_muted(),
                                                );
                                                if r_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                    state.start_theme_reveal(
                                                        r_rect.center(),
                                                        now_secs,
                                                        ac,
                                                        state.snapshot.config.background_brightness,
                                                    );
                                                    state.snapshot.config.background_image_path.clear();
                                                    state.snapshot.config.auto_adjust_palette = false;
                                                    state.snapshot.config.set_theme_accent_rgb(None);
                                                    state.bg_cache_key = None;
                                                    state.bg_texture = None;
                                                    state.bg_ambient_tint = None;
                                                    cfg_changed = true;
                                                }
                                            }
                                        });
                                    });
                                });

                                ui.add_space(12.0);
                                egui::Frame::none()
                                    .fill(Color32::from_rgb(22, 23, 28))
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                                    ))
                                    .rounding(Rounding::same(10.0))
                                    .inner_margin(Margin::symmetric(14.0, 12.0))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.vertical(|ui| {
                                            ui.add_enabled_ui(has_bg, |ui| {
                                                ui.horizontal(|ui| {
                                                    let (ic_r, _) = ui.allocate_exact_size(
                                                        Vec2::splat(16.0),
                                                        Sense::hover(),
                                                    );
                                                    paint_icon(
                                                        ui.painter(),
                                                        ic_r,
                                                        UiIcon::Palette,
                                                        if has_bg { ac } else { text_dim() },
                                                    );
                                                    ui.add_space(4.0);
                                                    ui.vertical(|ui| {
                                                        ui.set_max_width(ui.available_width() - 48.0);
                                                        ui.label(
                                                            RichText::new(tr_ui("Auto-Adjust Palette"))
                                                                .size(12.5)
                                                                .strong()
                                                                .color(text_primary()),
                                                        );
                                                        ui.label(
                                                            RichText::new(tr_ui(if has_bg {
                                                                "Pulls your accent color straight from your wallpaper."
                                                            } else {
                                                                "Pick a background above to unlock auto palette."
                                                            }))
                                                            .size(11.5)
                                                            .color(text_muted()),
                                                        );
                                                    });
                                                    ui.with_layout(
                                                        Layout::right_to_left(Align::Center),
                                                        |ui| {
                                                            if toggle_switch(
                                                                ui,
                                                                "ob_auto_palette",
                                                                &mut state.snapshot.config.auto_adjust_palette,
                                                                ac,
                                                            ) {
                                                                state.start_theme_reveal(
                                                                    ui.min_rect().center(),
                                                                    now_secs,
                                                                    ac,
                                                                    state.snapshot.config.background_brightness,
                                                                );
                                                                if state.snapshot.config.auto_adjust_palette {
                                                                    state.bg_cache_key = None;
                                                                    if let Some(rgb) =
                                                                        state.ensure_background_loaded(ui.ctx())
                                                                    {
                                                                        state.snapshot.config
                                                                            .set_theme_accent_rgb(Some(rgb));
                                                                    }
                                                                } else {
                                                                    state.snapshot.config
                                                                        .set_theme_accent_rgb(None);
                                                                }
                                                                cfg_changed = true;
                                                            }
                                                        },
                                                    );
                                                });
                                            });

                                            if has_bg {
                                                ui.add_space(10.0);
                                                let (div_r, _) = ui.allocate_exact_size(
                                                    Vec2::new(ui.available_width(), 1.0),
                                                    Sense::hover(),
                                                );
                                                ui.painter().rect_filled(
                                                    div_r,
                                                    Rounding::ZERO,
                                                    Color32::from_rgba_unmultiplied(255, 255, 255, 14),
                                                );
                                                ui.add_space(10.0);
                                                let half_w = ((ui.available_width() - 16.0) * 0.5).max(120.0);
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 16.0;
                                                    ui.allocate_ui_with_layout(
                                                        Vec2::new(half_w, 38.0),
                                                        Layout::top_down(Align::LEFT),
                                                        |ui| {
                                                            ui.horizontal(|ui| {
                                                                ui.label(
                                                                    RichText::new(tr_ui("Blur"))
                                                                        .size(11.5)
                                                                        .color(text_muted()),
                                                                );
                                                                ui.with_layout(
                                                                    Layout::right_to_left(Align::Center),
                                                                    |ui| {
                                                                        ui.label(
                                                                            RichText::new(format!(
                                                                                "{} px",
                                                                                state.snapshot.config.background_blur
                                                                            ))
                                                                            .size(11.5)
                                                                            .strong()
                                                                            .color(text_primary()),
                                                                        );
                                                                    },
                                                                );
                                                            });
                                                            let mut blur_f =
                                                                state.snapshot.config.background_blur as f32;
                                                            if custom_slider(
                                                                ui,
                                                                "ob_bg_blur",
                                                                &mut blur_f,
                                                                0.0,
                                                                40.0,
                                                                ac,
                                                            ) {
                                                                let next_blur = blur_f.round() as u32;
                                                                if next_blur != state.snapshot.config.background_blur
                                                                {
                                                                    state.snapshot.config.background_blur = next_blur;
                                                                    cfg_changed = true;
                                                                }
                                                            }
                                                        },
                                                    );
                                                    ui.allocate_ui_with_layout(
                                                        Vec2::new(half_w, 38.0),
                                                        Layout::top_down(Align::LEFT),
                                                        |ui| {
                                                            ui.horizontal(|ui| {
                                                                ui.label(
                                                                    RichText::new(tr_ui("Brightness"))
                                                                        .size(11.5)
                                                                        .color(text_muted()),
                                                                );
                                                                ui.with_layout(
                                                                    Layout::right_to_left(Align::Center),
                                                                    |ui| {
                                                                        ui.label(
                                                                            RichText::new(format!(
                                                                                "{}%",
                                                                                state
                                                                                    .snapshot
                                                                                    .config
                                                                                    .background_brightness
                                                                            ))
                                                                            .size(11.5)
                                                                            .strong()
                                                                            .color(text_primary()),
                                                                        );
                                                                    },
                                                                );
                                                            });
                                                            let mut br_f =
                                                                state.snapshot.config.background_brightness as f32;
                                                            if custom_slider(
                                                                ui,
                                                                "ob_bg_bright",
                                                                &mut br_f,
                                                                5.0,
                                                                100.0,
                                                                ac,
                                                            ) {
                                                                let next_b = br_f.round() as u32;
                                                                if next_b
                                                                    != state.snapshot.config.background_brightness
                                                                {
                                                                    state.snapshot.config.background_brightness =
                                                                        next_b;
                                                                    cfg_changed = true;
                                                                }
                                                            }
                                                        },
                                                    );
                                                });
                                            }
                                        });
                                    });

                                ui.add_space(12.0);
                                egui::Frame::none()
                                    .fill(Color32::from_rgb(22, 23, 28))
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                                    ))
                                    .rounding(Rounding::same(10.0))
                                    .inner_margin(Margin::symmetric(14.0, 12.0))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.vertical(|ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(tr_ui("Accent Color"))
                                                        .size(12.5)
                                                        .strong()
                                                        .color(text_primary()),
                                                );
                                                if state.snapshot.config.auto_adjust_palette && has_bg {
                                                    ui.with_layout(
                                                        Layout::right_to_left(Align::Center),
                                                        |ui| {
                                                            ui.label(
                                                                RichText::new(tr_ui("Auto from wallpaper"))
                                                                    .size(11.0)
                                                                    .color(ac),
                                                            );
                                                        },
                                                    );
                                                }
                                            });
                                            ui.add_space(10.0);
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 10.0;
                                                for swatch in AccentColor::ALL {
                                                    let sc = swatch.color();
                                                    let active = if is_medal_theme() {
                                                        !state.snapshot.config.auto_adjust_palette
                                                            && state.snapshot.config.medal_accent_rgb
                                                                == Some([sc.r(), sc.g(), sc.b()])
                                                    } else {
                                                        !state.snapshot.config.auto_adjust_palette
                                                            && state.snapshot.config.custom_accent_rgb.is_none()
                                                            && state.snapshot.config.accent_color == swatch
                                                    };
                                                    let (sr, sresp) = ui.allocate_exact_size(
                                                        Vec2::splat(28.0),
                                                        Sense::click(),
                                                    );
                                                    if active {
                                                        ui.painter().circle_stroke(
                                                            sr.center(),
                                                            13.0,
                                                            Stroke::new(2.0_f32, text_primary()),
                                                        );
                                                    } else if sresp.hovered() {
                                                        ui.painter().circle_stroke(
                                                            sr.center(),
                                                            12.5,
                                                            Stroke::new(1.2_f32, text_muted()),
                                                        );
                                                    }
                                                    ui.painter().circle_filled(sr.center(), 9.8, swatch.color());
                                                    if sresp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                        state.start_theme_reveal(
                                                            sr.center(),
                                                            now_secs,
                                                            ac,
                                                            state.snapshot.config.background_brightness,
                                                        );
                                                        state.snapshot.config.auto_adjust_palette = false;
                                                        state.snapshot.config.accent_color = swatch;
                                                        if is_medal_theme() {
                                                            state.snapshot.config.set_theme_accent_rgb(
                                                                Some([sc.r(), sc.g(), sc.b()]),
                                                            );
                                                        } else {
                                                            state.snapshot.config.custom_accent_rgb = None;
                                                        }
                                                        cfg_changed = true;
                                                    }
                                                }
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    let mut rgb = [ac.r(), ac.g(), ac.b()];
                                                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                                                        state.snapshot.config.auto_adjust_palette = false;
                                                        state.snapshot.config.set_theme_accent_rgb(Some(rgb));
                                                        cfg_changed = true;
                                                    }
                                                });
                                            });
                                        });
                                    });

                                if cfg_changed {
                                    state.push_config_update(now_secs);
                                }
                            }
                            _ => {
                                if !state.external_scan_done {
                                    state.external_scan_done = true;
                                    state.send_async(IpcRequest::ScanExternalClips);
                                }
                                ui.label(
                                    RichText::new(tr_ui("Coming from another clipper?"))
                                        .size(21.0)
                                        .strong()
                                        .color(text_primary()),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(tr_ui(
                                        "We can import your existing clips into Rewind with your permission.",
                                    ))
                                    .size(12.0)
                                    .color(text_muted()),
                                );
                                ui.add_space(12.0);
                                render_external_import_body(ui, state, ac, now_secs, false);
                            }
                        }
}

fn onboarding_seg_btn(
    ui: &mut Ui,
    w: f32,
    h: f32,
    label: &str,
    sel: bool,
    ac: Color32,
) -> bool {
    let text = tr_ui(label);
    let (sr, sresp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    sresp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text));
    let fill = if sel {
        ac
    } else if sresp.hovered() {
        Color32::from_rgb(32, 34, 41)
    } else {
        Color32::from_rgb(22, 23, 28)
    };
    ui.painter().rect_filled(sr, Rounding::same(8.0), fill);
    if !sel {
        ui.painter().rect_stroke(
            sr,
            Rounding::same(8.0),
            Stroke::new(
                1.0_f32,
                Color32::from_rgba_unmultiplied(255, 255, 255, 20),
            ),
        );
    }
    ui.painter().text(
        sr.center(),
        egui::Align2::CENTER_CENTER,
        text,
        FontId::proportional(11.5),
        if sel { contrasting_fg(ac) } else { text_primary() },
    );
    sresp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn onboarding_pill(ui: &mut Ui, label: &str, primary: bool, accent: Color32) -> bool {
    let label = tr_ui(label);
    let text_w = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(13.0), text_primary())
        .size()
        .x;
    let w = (text_w + 30.0).max(80.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let hov = resp.hovered();
    let fill = if primary {
        if hov { accent.gamma_multiply(1.10) } else { accent }
    } else if hov {
        Color32::from_rgb(32, 34, 41)
    } else {
        Color32::from_rgb(22, 23, 28)
    };
    let fg = if primary { contrasting_fg(accent) } else { text_primary() };
    ui.painter().rect_filled(rect, Rounding::same(8.0), fill);
    if !primary {
        ui.painter().rect_stroke(
            rect,
            Rounding::same(8.0),
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 22)),
        );
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(13.0),
        fg,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn paint_tour_spotlight(
    painter: &egui::Painter,
    screen: Rect,
    target: Rect,
    accent: Color32,
    t: f32,
) {
    let dim = Color32::from_rgba_unmultiplied(6, 8, 13, (175.0 * t) as u8);
    let top = Rect::from_min_max(screen.left_top(), Pos2::new(screen.right(), target.top()));
    let bottom = Rect::from_min_max(Pos2::new(screen.left(), target.bottom()), screen.right_bottom());
    let left = Rect::from_min_max(
        Pos2::new(screen.left(), target.top()),
        Pos2::new(target.left(), target.bottom()),
    );
    let right = Rect::from_min_max(
        Pos2::new(target.right(), target.top()),
        Pos2::new(screen.right(), target.bottom()),
    );
    for r in [top, bottom, left, right] {
        if r.width() > 0.0 && r.height() > 0.0 {
            painter.rect_filled(r, Rounding::ZERO, dim);
        }
    }
    painter.rect_stroke(
        target.expand(3.0),
        Rounding::same(14.0),
        Stroke::new(
            2.0_f32,
            Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), (230.0 * t) as u8),
        ),
    );
}

fn compute_timeline_segments(
    start: f32,
    end: f32,
    cuts: &[(f32, f32)],
    splits: &[f32],
) -> Vec<(f32, f32)> {
    let s0 = start.max(0.0);
    let e0 = end.max(s0 + 0.1);
    let mut c: Vec<(f32, f32)> = cuts
        .iter()
        .filter_map(|&(a, b)| {
            let cs = a.min(b).clamp(s0, e0);
            let ce = a.max(b).clamp(s0, e0);
            if ce - cs > 0.05 { Some((cs, ce)) } else { None }
        })
        .collect();
    c.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut merged: Vec<(f32, f32)> = Vec::new();
    for (cs, ce) in c {
        if let Some(last) = merged.last_mut() {
            if cs <= last.1 + 0.02 {
                last.1 = last.1.max(ce);
                continue;
            }
        }
        merged.push((cs, ce));
    }
    let mut kept = Vec::new();
    let mut cur = s0;
    for (cs, ce) in merged {
        if cs - cur > 0.05 {
            kept.push((cur, cs));
        }
        cur = cur.max(ce);
    }
    if e0 - cur > 0.05 {
        kept.push((cur, e0));
    }

    let mut sp = splits.to_vec();
    sp.sort_by(|x, y| x.total_cmp(y));
    let mut out = Vec::new();
    for (ks, ke) in kept {
        let mut c_s = ks;
        for &p in &sp {
            if p > c_s + 0.12 && p < ke - 0.12 {
                out.push((c_s, p));
                c_s = p;
            }
        }
        out.push((c_s, ke));
    }
    out
}


#[cfg(test)]
mod medal_ui_tests {
    use super::*;

    fn test_clip(id: i64, favorite: bool) -> ClipRecord {
        ClipRecord {
            id,
            file_path: format!("C:/clips/{id}.mp4"),
            thumb_path: String::new(),
            title: "Clutch".to_owned(),
            game: "Valorant".to_owned(),
            duration_secs: 30.0,
            width: 1920,
            height: 1080,
            fps: 120,
            codec: "h264".to_owned(),
            size_bytes: 1024,
            created_at_unix: 100,
            favorite,
            collection: None,
        }
    }

    #[test]
    fn medal_palette_matches_tokens_and_is_frameless() {
        let medal = UiPalette::medal_dark();
        assert_eq!(medal.bar_bg, Color32::from_rgb(0x16, 0x16, 0x17));
        assert_eq!(medal.sidebar_bg, Color32::from_rgb(0x1F, 0x1F, 0x20));
        assert_eq!(medal.card_bg, Color32::from_rgb(0x16, 0x16, 0x17));
        assert_eq!(medal.card_hover, Color32::from_rgb(0x28, 0x28, 0x29));
        assert_eq!(medal.pill_bg, Color32::from_rgb(0x28, 0x28, 0x29));
        assert_eq!(medal.popover_bg, Color32::from_rgb(0x1F, 0x1F, 0x20));
        assert_eq!(medal.border, Color32::from_rgb(0x3B, 0x3B, 0x3C));
        assert_eq!(medal.border_bright, Color32::from_rgb(0x4E, 0x4E, 0x4F));
        assert_eq!(medal.icon_box_bg, Color32::from_rgb(0x28, 0x28, 0x29));
        assert_eq!(medal.divider_col, Color32::from_rgb(0x3B, 0x3B, 0x3C));
        assert_eq!(medal.track_bg, Color32::from_rgb(0x43, 0x43, 0x44));
        assert_eq!(medal.nav_hover_bg, Color32::from_rgb(0x28, 0x28, 0x29));
        assert!(medal.card_frameless);
        assert_eq!(MEDAL_CANVAS, Color32::from_rgb(0, 0, 0));
        assert_eq!(MEDAL_BAR_BG, Color32::from_rgb(0x16, 0x16, 0x17));
        assert_eq!(MEDAL_DIVIDER, Color32::from_rgb(0x28, 0x28, 0x29));
        assert_eq!(MEDAL_LIB_DIVIDER, Color32::TRANSPARENT);
        assert_eq!(MEDAL_PRIMARY, Color32::from_rgb(255, 255, 255));
        assert_eq!(MEDAL_MUTED, Color32::from_rgb(0xB3, 0xB1, 0xB6));
        assert_eq!(MEDAL_DIM, Color32::from_rgb(0x8E, 0x8E, 0x8E));
        assert_eq!(MEDAL_KEYCAP_BG, Color32::from_rgb(0x1F, 0x1F, 0x20));
        assert_eq!(MEDAL_KEYCAP_BORDER, Color32::from_rgb(0x1F, 0x1F, 0x20));
        assert_eq!(MEDAL_SEG_BG, Color32::from_rgb(0x1F, 0x1F, 0x20));
        assert_eq!(MEDAL_SEG_BORDER, Color32::from_rgb(0x3B, 0x3B, 0x3C));
        assert_eq!(MEDAL_SEG_ACTIVE, Color32::from_rgb(0x3F, 0x3F, 0x40));
        assert_eq!(MEDAL_RAIL_INACTIVE, Color32::from_rgb(0xB3, 0xB1, 0xB6));
        let rewind = UiPalette::default_dark();
        assert!(!rewind.card_frameless);
        assert_ne!(rewind.bar_bg, medal.bar_bg);
        assert_ne!(rewind.sidebar_bg, medal.sidebar_bg);
        assert_ne!(rewind.card_bg, medal.card_bg);
        assert_ne!(rewind.pill_bg, medal.pill_bg);
        assert_ne!(rewind.track_bg, medal.track_bg);
    }

    #[test]
    fn favorites_section_hides_at_zero_and_shows_with_one() {
        assert!(!medal_show_favorites_section(&FilterPill::AllClips, NavTab::Home, &[]));
        assert!(!medal_show_favorites_section(
            &FilterPill::AllClips,
            NavTab::Home,
            &[test_clip(1, false), test_clip(2, false)]
        ));
        assert!(medal_show_favorites_section(
            &FilterPill::AllClips,
            NavTab::Home,
            &[test_clip(1, true), test_clip(2, false)]
        ));
        assert!(medal_show_favorites_section(
            &FilterPill::Game("Valorant".to_owned()),
            NavTab::AllClips,
            &[test_clip(1, true)]
        ));
        assert!(!medal_show_favorites_section(
            &FilterPill::Favorites,
            NavTab::AllClips,
            &[test_clip(1, true)]
        ));
        assert!(!medal_show_favorites_section(
            &FilterPill::AllClips,
            NavTab::Favorites,
            &[test_clip(1, true)]
        ));
    }

    #[test]
    fn medal_segments_and_keycaps_split() {
        assert_eq!(MedalFilterSegment::ALL.len(), 4);
        assert_eq!(MedalFilterSegment::Recent.label(), "Recent");
        assert_eq!(MedalFilterSegment::Favorites.label(), "Favorites");
        assert_eq!(MedalFilterSegment::Longest.label(), "Longest");
        assert_eq!(MedalFilterSegment::Largest.label(), "Largest");
        assert_eq!(hotkey_keycaps("ALT+F7"), vec!["ALT".to_owned(), "F7".to_owned()]);
        assert!(hotkey_keycaps("None").is_empty());
    }
}
