mod clip;
mod home;
mod icons;
mod library;
mod motion;
pub mod panels;
mod settings;
mod shell;
mod skin;
mod widgets;

use super::*;
use crate::state::GameDeckSummary;
use egui::TextureHandle;
use icons::Icon;
use skin::*;
pub(super) use skin::{canvas, hairline, ink, ink_muted, pick, surface_1, surface_2, surface_3};
use widgets::*;
pub(super) use widgets::popup_frame;

pub(super) const CANVAS: Color32 = Color32::from_rgb(0x09, 0x09, 0x09);
pub(super) const SURFACE_1: Color32 = Color32::from_rgb(0x14, 0x14, 0x14);
pub(super) const SURFACE_2: Color32 = Color32::from_rgb(0x1C, 0x1C, 0x1C);
pub(super) const SURFACE_3: Color32 = Color32::from_rgb(0x2A, 0x2A, 0x2A);
pub(super) const HAIRLINE: Color32 = Color32::from_rgb(0x26, 0x26, 0x26);
pub(super) const INK: Color32 = Color32::WHITE;
pub(super) const INK_MUTED: Color32 = Color32::from_rgb(0x99, 0x99, 0x99);
const HOVER: Color32 = Color32::from_rgba_premultiplied(18, 18, 18, 18);
const HOVER_ON_BUTTON: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 36);
const PRESSED_ON_BUTTON: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 71);

const TOP_BAR_H: f32 = 64.0;
const GAP: f32 = 20.0;

pub(super) use clip::wheel_volume as player_wheel_volume;
pub(super) use library::{close_clip_menu, open_clip_menu};
pub(super) use motion::{fold, fold_open, fold_turn, follow_id, turn_fold, Follow};
pub(super) use widgets::{
    arrow, flyout_begin_nav, flyout_close, flyout_finish, flyout_flipped, flyout_is_open,
    flyout_place, flyout_trigger, FlyoutNav,
};
pub(super) use settings::{advanced_fold, audio_app_choices, color_sliders, color_value, custom_fps_max, custom_track_conflict, display_hz_for_ui, effective_max_fps, finish_jump, fit_frame_rate, found, gpu_fps_limit_for_ui, jump_to, land_section, land_setting, mark_top, note_search, open_custom_fps_editor, keystroke_preview_size, keystroke_sliders, keystroke_wait, push_to_talk_hint, sanitize_custom_track_name, secondary_clip_length_label, secondary_save_clip_hint, Fold, COLOR_FOLD, COLOR_PREVIEW, KEYSTROKES, KEYSTROKE_FOLD, KEYSTROKE_DESKTOP, KEYSTROKE_MOUSE, KEYSTROKE_PREVIEW, KEYSTROKE_WAIT, PAGES, POPUP_FOLD, SECONDARY_CLIP_LENGTHS, SHARPEN_HINT, SNIP_FOLD, SNIP_FOLD_STORE, SOUND_FOLD, SOUND_VOLUME, TAKE_SNIP};

pub(super) fn settings_page(category: SettingsCategory) -> &'static settings::Page {
    &PAGES[settings::page_of(category)]
}

pub(super) fn settings_found(category: SettingsCategory, query: &str) -> bool {
    found(settings_page(category).title, query)
}

#[cfg(test)]
pub(super) use motion::{open_fold, set_reduced};
#[cfg(test)]
pub(super) use settings::{GAMES_FOLD, TIMING_FOLD, push_to_talk_shared_with, push_to_talk_unbound, render as render_v1_settings};

#[cfg(test)]
pub(super) fn last_settings_page() -> SettingsCategory {
    settings::last_page()
}

fn gap() -> f32 {
    pick(GAP, 12.5)
}
const HOVER_SECS: f32 = motion::QUICK;
const HOLD_SECS: f32 = 0.65;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Accent {
    main: Color32,
    button: Color32,
    on_button: Color32,
    active: Color32,
    text: Color32,
    soft: Color32,
    glow: f32,
}

const WHITE: Accent = Accent {
    main: INK,
    button: INK,
    on_button: Color32::BLACK,
    active: SURFACE_2,
    text: INK,
    soft: SURFACE_2,
    glow: 0.16,
};
const PURPLE: Accent = Accent {
    main: Color32::from_rgb(0x8B, 0x5C, 0xF6),
    button: Color32::from_rgb(0x7C, 0x4D, 0xF0),
    on_button: Color32::WHITE,
    active: Color32::from_rgb(0x32, 0x24, 0x5C),
    text: Color32::from_rgb(0x8B, 0x5C, 0xF6),
    soft: Color32::from_rgb(0x32, 0x24, 0x5C),
    glow: 0.34,
};
const BLUE: Accent = Accent {
    main: Color32::from_rgb(0x4C, 0x8D, 0xFF),
    button: Color32::from_rgb(0x2D, 0x6C, 0xEB),
    on_button: Color32::WHITE,
    active: Color32::from_rgb(0x18, 0x2E, 0x58),
    text: Color32::from_rgb(0x4C, 0x8D, 0xFF),
    soft: Color32::from_rgb(0x18, 0x2E, 0x58),
    glow: 0.34,
};

impl Accent {
    fn from_color(color: Color32) -> Self {
        [WHITE, PURPLE, BLUE]
            .into_iter()
            .find(|a| a.main == color)
            .unwrap_or_else(|| {
                let active = lerp_color(CANVAS, color, 0.33);
                Accent {
                    main: color,
                    button: color,
                    on_button: contrasting_fg(color),
                    active,
                    text: color,
                    soft: active,
                    glow: 0.34,
                }
            })
    }

    fn refreshed(color: Color32) -> Self {
        let [r, g, b, _] = color.to_array();
        let (main, button, text, soft, glow) = match (r, g, b) {
            (255, 255, 255) => (ink(), Color32::WHITE, ink(), 0.12, 0.09),
            (0x4C, 0x8D, 0xFF) => {
                let button = Color32::from_rgb(0x2D, 0x6C, 0xEB);
                (color, button, Color32::from_rgb(0x94, 0xBC, 0xFF), 0.16, 0.15)
            }
            (0xF4, 0x3F, 0x5E) => {
                let button = Color32::from_rgb(0xE1, 0x1D, 0x48);
                (color, button, Color32::from_rgb(0xFF, 0x80, 0x95), 0.16, 0.13)
            }
            _ => (color, color, lerp_color(color, Color32::WHITE, 0.4), 0.16, 0.14),
        };
        Accent {
            main,
            button,
            on_button: match button {
                Color32::WHITE => SHELL,
                _ if button == color => contrasting_fg(button),
                _ => Color32::WHITE,
            },
            active: ink(),
            text,
            soft: main.gamma_multiply(soft),
            glow,
        }
    }
}

thread_local! {
    static ACCENT: std::cell::Cell<Accent> = const { std::cell::Cell::new(WHITE) };
}

fn accent() -> Accent {
    ACCENT.with(|a| a.get())
}

pub(super) fn begin_frame(ctx: &egui::Context, color: Color32, eco: bool, picture: Option<u32>) {
    set_see_through(picture);
    motion::set_reduced(eco || !rewind::win_ffi::window_animations_on());
    ACCENT.with(|a| a.set(pick(Accent::from_color(color), Accent::refreshed(color))));
    clear_popup_rects(ctx);
    let tip_fill = pick(surface_3(), track());
    if ctx.style().visuals.window_fill != tip_fill {
        ctx.style_mut(|s| {
            s.visuals.window_fill = tip_fill;
            s.visuals.window_stroke =
                Stroke::new(1.0_f32, Color32::from_rgba_premultiplied(20, 20, 20, 20));
            s.visuals.menu_rounding = Rounding::same(10.0);
            s.visuals.popup_shadow = Shadow::NONE;
            s.spacing.menu_margin = Margin::symmetric(12.0, 8.0);
            s.interaction.tooltip_delay = 0.35;
            s.animation_time = motion::QUICK;
        });
    }
}

pub(super) fn paint_background(ctx: &egui::Context, with_image: bool) {
    if refresh() {
        shell::paint_background(ctx, with_image);
        return;
    }
    let rect = ctx.screen_rect();
    let painter = ctx
        .layer_painter(egui::LayerId::background())
        .with_clip_rect(rect);
    if !with_image {
        painter.rect_filled(rect, Rounding::ZERO, canvas());
    }
    let a = accent();
    let inner = a.main.gamma_multiply(a.glow);
    let center = rect.right_top();
    let radius = Vec2::new(rect.width() * 0.53, rect.height() * 0.57);
    const STEPS: u32 = 48;
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, inner);
    for i in 0..=STEPS {
        let ang = FRAC_PI_2 + i as f32 / STEPS as f32 * FRAC_PI_2;
        let edge = center + Vec2::new(ang.cos() * radius.x, ang.sin() * radius.y);
        mesh.colored_vertex(edge, Color32::TRANSPARENT);
    }
    for i in 1..=STEPS {
        mesh.add_triangle(0, i, i + 1);
    }
    painter.add(Shape::mesh(mesh));
}

pub(super) fn note_zoom_factor(ctx: &egui::Context) {
    let now = ctx.zoom_factor();
    ctx.data_mut(|d| d.insert_temp(Id::new("v1_prev_zoom"), now));
}

pub(super) fn app_zoom(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    const SIZES: [u32; 3] = [100, 125, 150];
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    let input_zoom = ctx
        .data(|d| d.get_temp::<f32>(Id::new("v1_prev_zoom")))
        .unwrap_or(1.0);
    let monitor_h = rewind::win_ffi::own_monitor_logical_height()
        .or_else(|| ctx.input(|i| i.viewport().monitor_size).map(|m| m.y * input_zoom));
    let window_w = ctx.screen_rect().width() * ctx.zoom_factor();
    let auto = auto_app_size(monitor_h.unwrap_or(0.0), window_w);
    let current = match state.snapshot.config.app_size_pct {
        0 => auto,
        pct => pct.clamp(SIZES[0], SIZES[2]),
    };
    let step = ctx.input_mut(|i| {
        let plus = i.consume_key(egui::Modifiers::COMMAND, Key::Plus)
            || i.consume_key(egui::Modifiers::COMMAND, Key::Equals);
        let minus = i.consume_key(egui::Modifiers::COMMAND, Key::Minus);
        plus as i32 - minus as i32
    });
    if step != 0 {
        let at = SIZES.iter().position(|s| *s >= current).unwrap_or(0) as i32;
        let next = SIZES[(at + step).clamp(0, SIZES.len() as i32 - 1) as usize];
        if state.snapshot.config.app_size_pct != next {
            state.snapshot.config.app_size_pct = next;
            state.push_config_update(now_secs);
        }
    }
    let target = match state.snapshot.config.app_size_pct {
        0 => auto,
        pct => pct.clamp(SIZES[0], SIZES[2]),
    };
    let zoom = target as f32 / 100.0;
    let now_zoom = ctx.zoom_factor();
    note_zoom_factor(ctx);
    if (now_zoom - zoom).abs() > 0.001 {
        ctx.set_zoom_factor(zoom);
    }
}

fn auto_app_size(monitor_points_h: f32, window_points_w: f32) -> u32 {
    match (monitor_points_h, window_points_w) {
        (h, w) if h >= 1600.0 && w >= 1440.0 => 150,
        (h, w) if h >= 1300.0 && w >= 1200.0 => 125,
        _ => 100,
    }
}

pub(super) fn render_top_bar(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    now_secs: f64,
    blocked: bool,
) {
    find_shortcut(ctx, state, blocked);
    if refresh() {
        shell::render_top_bar(ctx, state, now_secs, blocked);
        shell::render_rail(ctx, state, blocked);
        return;
    }
    egui::TopBottomPanel::top("v1_top_bar")
        .exact_height(TOP_BAR_H)
        .frame(egui::Frame::none())
        .show_separator_line(false)
        .show(ctx, |ui| {
            let bar = ui.max_rect();
            ui.painter()
                .hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0_f32, hairline()));
            let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            let drag = ui.interact(bar, Id::new("v1_bar_drag"), Sense::click_and_drag());
            if drag.drag_started_by(egui::PointerButton::Primary) {
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }
            if drag.double_clicked() {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
            }

            let mut x = bar.right();
            for (icon, tip) in [
                (Icon::Close, "Close"),
                (Icon::Maximize, if maximized { "Restore" } else { "Maximize" }),
                (Icon::Minimize, "Minimize"),
            ] {
                let rect = Rect::from_min_max(
                    Pos2::new(x - 42.0, bar.top()),
                    Pos2::new(x, bar.bottom() - 1.0),
                );
                x -= 42.0;
                let hit = click(ui, rect, Id::new(("v1_window", tip)), tr_ui(tip), true);
                let over = if icon == Icon::Close { danger() } else { HOVER };
                ui.painter()
                    .rect_filled(rect, Rounding::ZERO, over.gamma_multiply(hit.hover));
                icons::paint(
                    ui.painter(),
                    Rect::from_center_size(rect.center(), Vec2::splat(14.0)),
                    icon,
                    lerp_color(ink_muted(), ink(), hit.hover),
                );
                if hit.clicked() {
                    match icon {
                        Icon::Close => request_close(ctx, state),
                        Icon::Maximize => {
                            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized))
                        }
                        _ => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
                    }
                }
            }
            if blocked {
                ui.disable();
            }

            let cy = bar.center().y - 0.5;
            let update = Rect::from_center_size(Pos2::new(x - 32.0, cy), Vec2::splat(32.0));
            panels::updates_button(ui, state, update);
            let logo = Rect::from_min_size(Pos2::new(24.0, cy - 16.0), Vec2::splat(32.0));
            let hit = click(ui, logo, Id::new("v1_logo"), tr_ui("Home"), true);
            if let Some(tex) = &state.app_icon_texture {
                let uv = Rect::from_min_max(Pos2::new(0.095, 0.095), Pos2::new(0.905, 0.905));
                picture(ui, tex.id(), logo, 7.0, uv, Color32::WHITE);
                if accent().main == WHITE.main {
                    let brighter = Color32::from_rgba_premultiplied(130, 130, 130, 0);
                    picture(ui, tex.id(), logo, 7.0, uv, brighter);
                }
                let edge = Stroke::new(1.0_f32, accent().main.gamma_multiply(0.6));
                ui.painter().rect_stroke(logo.shrink(0.5), Rounding::same(7.0), edge);
            }
            if hit.clicked() {
                go_to(ctx, state, NavTab::Home);
            }
            let recorder_right = panels::recorder_button(ui, state, 76.0, cy, now_secs);

            let tabs = [
                (NavTab::Home, "Home"),
                (NavTab::AllClips, "Library"),
                (NavTab::Favorites, "Favorites"),
                (NavTab::Settings, "Settings"),
            ];
            let widths = tabs.map(|(_, l)| text_w(ui, tr_ui(l), label_font()) + 28.0);
            let total: f32 = widths.iter().sum::<f32>() + 6.0;
            let free = update.left() - recorder_right - total - 64.0;
            let storage_left = storage_ring(ui, state, update.left() - 16.0, cy, free > 210.0);
            let search_w = 220.0_f32
                .min(storage_left - 16.0 - recorder_right - total - 32.0)
                .max(100.0);
            let search = Rect::from_min_size(
                Pos2::new(storage_left - 16.0 - search_w, cy - 18.0),
                Vec2::new(search_w, 36.0),
            );
            let mut tx = (bar.center().x - total * 0.5)
                .min(search.left() - 16.0 - total)
                .max(recorder_right + 16.0);
            let tabs_left = tx;
            let mark = ui.painter().add(Shape::Noop);
            for ((tab, label), w) in tabs.into_iter().zip(widths) {
                let rect = Rect::from_min_size(Pos2::new(tx, cy - 18.0), Vec2::new(w, 36.0));
                tx += w + 2.0;
                let selected = state.active_tab == tab;
                if selected {
                    highlight(ui, mark, Id::new("v1_tabs"), label, rect, 18.0);
                }
                if pill(ui, rect, Id::new(("v1_tab", label)), tr_ui(label), selected).clicked() {
                    go_to(ctx, state, tab);
                }
            }
            let settings_tab =
                Rect::from_min_max(Pos2::new(tx - widths[3] - 2.0, cy - 18.0), Pos2::new(tx - 2.0, cy + 18.0));
            ctx.data_mut(|d| {
                d.insert_temp(
                    Id::new("v1_tour_targets"),
                    [
                        Rect::from_min_max(Pos2::new(76.0, cy - 19.0), Pos2::new(recorder_right, cy + 19.0)),
                        Rect::from_min_max(Pos2::new(tabs_left, cy - 18.0), Pos2::new(settings_tab.left(), cy + 18.0)),
                        settings_tab,
                    ],
                )
            });

            let before = state.search_query.clone();
            search_field(
                ui,
                search,
                Id::new("v1_search"),
                &mut state.search_query,
                tr_ui("Search clips or games"),
                18.0,
                glass(surface_1()),
            );
            search_typed(ctx, state, &before);
        });
}

fn find_shortcut(ctx: &egui::Context, state: &RewindUiState, blocked: bool) {
    let pressed = ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::F));
    if pressed && !blocked && state.selected_clip_id.is_none() {
        let id = Id::new("v1_search");
        ctx.data_mut(|d| d.insert_temp(id.with("open"), true));
        ctx.memory_mut(|m| m.request_focus(id));
    }
}

fn search_typed(ctx: &egui::Context, state: &mut RewindUiState, before: &str) {
    if state.search_query == before || state.search_query.trim().is_empty() {
        return;
    }
    if state.active_tab != NavTab::Favorites {
        state.filter_pill = FilterPill::AllClips;
        if state.active_tab != NavTab::AllClips {
            state.navigate(NavTab::AllClips);
        }
    }
    if state.selected_clip_id.is_some() {
        clip::leave(ctx, state, clip::Leave::Close(None));
    }
}

fn clip_age(clip: &ClipRecord) -> String {
    translated_age(&clip.relative_time(rewind::win_ffi::unix_now_secs()))
}

pub fn translated_age(age: &str) -> String {
    match age.find(|c: char| !c.is_ascii_digit()) {
        Some(at) if at > 0 => tr_ui(&format!("{{}}{}", &age[at..])).replace("{}", &age[..at]),
        _ => tr_ui(age).to_owned(),
    }
}

pub fn quality_label(cfg: &rewind::config::AppConfig) -> String {
    format!("{} {}fps", tr_ui(cfg.resolution.label()), cfg.effective_fps())
}

fn go_to(ctx: &egui::Context, state: &mut RewindUiState, tab: NavTab) {
    if state.selected_clip_id.is_some() {
        clip::leave(ctx, state, clip::Leave::Close(Some(tab)));
    } else {
        state.navigate(tab);
    }
}

fn request_close(ctx: &egui::Context, state: &mut RewindUiState) {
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

fn storage_ring(ui: &mut Ui, state: &mut RewindUiState, right: f32, cy: f32, roomy: bool) -> f32 {
    let used = state.used_storage_gb();
    let limit = state.snapshot.config.max_storage_gb;
    let text = storage_text(used);
    let w = if roomy { text_w(ui, &text, caption_font()) + 8.0 } else { 0.0 };
    let rect = Rect::from_min_max(
        Pos2::new(right - w - 20.0, cy - 14.0),
        Pos2::new(right, cy + 14.0),
    );
    let hit = click(ui, rect, Id::new("v1_storage"), tr_ui("Storage"), true);
    storage_circle(ui, Pos2::new(rect.left() + 10.0, cy), 8.5, used, limit);
    if roomy {
        let color = lerp_color(ink_muted(), ink(), hit.hover);
        text_right(ui, rect.right(), cy, &text, caption_font(), color);
    }
    let clicked = hit.clicked();
    storage_tip(hit.resp, state, used, limit);
    if clicked {
        panels::open_settings(ui.ctx(), state, SettingsCategory::Storage);
    }
    rect.left()
}

fn storage_circle(ui: &Ui, center: Pos2, radius: f32, used: f32, limit: u32) {
    let base = pick(Color32::from_rgb(0x4A, 0x4A, 0x4A), track());
    ui.painter()
        .circle_stroke(center, radius, Stroke::new(3.0_f32, base));
    let share = if limit > 0 {
        (used / limit as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if share > 0.0 {
        let n = (share * 40.0).ceil().max(2.0) as usize;
        let pts = (0..=n)
            .map(|i| {
                let a = -FRAC_PI_2 + TAU * share * i as f32 / n as f32;
                center + Vec2::angled(a) * radius
            })
            .collect();
        ui.painter()
            .add(Shape::line(pts, Stroke::new(3.0_f32, accent().main)));
    }
}

fn storage_tip(resp: Response, state: &RewindUiState, used: f32, limit: u32) {
    let drive = state.snapshot.config.clips_folder.chars().take(2).collect::<String>();
    let detail = if limit > 0 {
        format!("{used:.1} GB {} {limit} GB {}", tr_ui("of"), tr_ui("used"))
    } else {
        format!("{used:.1} GB {}", tr_ui("used"))
    };
    tip(resp, &format!("{} {drive}", tr_ui("Drive")), &detail);
}

fn storage_text(gb: f32) -> String {
    if gb < 0.05 {
        "0 GB".to_owned()
    } else {
        format!("{gb:.1} GB")
    }
}

fn page(ui: &mut Ui, id: impl Into<ScrollKey>, add: impl FnOnce(&mut Ui)) {
    smooth_bounce_scroll(ui, id, |ui| {
        egui::Frame::none()
            .inner_margin(pick(Margin::symmetric(40.0, 32.0), Margin::symmetric(24.0, 20.0)))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                add(ui);
            });
    });
}

pub(super) fn enter_page(ctx: &egui::Context, tab: NavTab) -> (f32, Vec2) {
    let (t, side) = motion::swap(ctx, Id::new("v1_page"), tab as i32, motion::PAGE);
    (t, Vec2::new(side * (1.0 - t) * 16.0, 0.0))
}

pub(super) fn enter_layer(ctx: &egui::Context, shown: &Response) {
    if !is_medal_theme() {
        motion::enter(ctx, shown.layer_id, Some(shown.rect.center()));
    }
}

pub(super) fn fly_clip(ctx: &egui::Context, state: &RewindUiState) -> f32 {
    motion::fly(ctx, state.selected_clip_id, state.modal_fullscreen)
}

pub(super) fn render_page(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64) {
    match state.active_tab {
        NavTab::Home if refresh() => home::render_refresh(ui, state, now_secs),
        NavTab::Home => home::render(ui, state, now_secs),
        NavTab::Folders if refresh() => library::render_folders(ui, state, now_secs),
        NavTab::AllClips | NavTab::Favorites | NavTab::Folders => {
            library::render(ui, state, now_secs)
        }
        NavTab::Settings => settings::render(ui, state, now_secs),
    }
}

pub(super) use clip::{
    fullscreen_controls, leave as leave_clip, marker_display_label, paint_marker_glyph,
    render as render_clip, render_leaving as render_clip_leaving, Leave, Page as ClipPage,
    BOOKMARK_MARKER_COLOR,
};
pub(super) use library::{render_clip_menu, render_selection_bar};
pub(super) use motion::{leave as leave_layers, reduced as reduced_motion};
pub(super) use settings::render_hotkey_screen;
pub(super) use widgets::popup_was_open;
#[cfg(test)]
pub(super) use widgets::{popup, set_popup, menu_pick, clear_popup_rects};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawn_accents_use_the_design_values_and_others_are_derived() {
        assert_eq!(Accent::from_color(AccentColor::White.color()), WHITE);
        assert_eq!(Accent::from_color(AccentColor::Purple.color()), PURPLE);
        assert_eq!(Accent::from_color(AccentColor::Blue.color()), BLUE);
        let amber = Accent::from_color(AccentColor::Amber.color());
        assert_eq!(amber.button, AccentColor::Amber.color());
        assert_eq!(amber.active, lerp_color(CANVAS, amber.main, 0.33));
    }

    #[test]
    fn auto_app_size_follows_the_monitor() {
        assert_eq!(auto_app_size(0.0, 1920.0), 100);
        assert_eq!(auto_app_size(1080.0, 1280.0), 100);
        assert_eq!(auto_app_size(1440.0, 1600.0), 125);
        assert_eq!(auto_app_size(2160.0, 1920.0), 150);
        assert_eq!(auto_app_size(2160.0, 1280.0), 125);
        assert_eq!(auto_app_size(2160.0, 960.0), 100);
    }

    #[test]
    fn auto_app_zoom_settles_without_oscillating_across_monitor_sizes_and_theme_switches() {
        for (monitor_points_h, want_zoom) in [
            (1080.0_f32, 1.0_f32),
            (1440.0, 1.25),
            (1600.0, 1.5),
            (2160.0, 1.5),
        ] {
            let ctx = egui::Context::default();
            let mut state = RewindUiState::for_tests();
            state.snapshot.config.app_size_pct = 0;
            let mut seen = Vec::new();
            for frame in 0..20 {
                let pre_zoom = ctx.zoom_factor();
                let mut input = egui::RawInput {
                    time: Some(frame as f64 * 0.016),
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .monitor_size = Some(Vec2::new(2560.0 / pre_zoom, monitor_points_h / pre_zoom));
                let _ = ctx.run(input, |ctx| {
                    app_zoom(ctx, &mut state, frame as f64 * 0.016);
                    seen.push(ctx.zoom_factor());
                });
            }
            for (i, &z) in seen.iter().enumerate().skip(1) {
                assert!(
                    (z - want_zoom).abs() < 0.001,
                    "monitor_h={monitor_points_h} frame {i}: expected {want_zoom}, got {z} (all={seen:?})"
                );
            }
        }

        let ctx = egui::Context::default();
        let mut state = RewindUiState::for_tests();
        state.snapshot.config.app_size_pct = 0;
        let run_step = |frame: usize, monitor_h: f32, medal: bool, state: &mut RewindUiState| -> f32 {
            let pre_zoom = ctx.zoom_factor();
            let mut input = egui::RawInput {
                time: Some(frame as f64 * 0.016),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .monitor_size = Some(Vec2::new(2560.0 / pre_zoom, monitor_h / pre_zoom));
            let mut z = 0.0;
            let _ = ctx.run(input, |ctx| {
                if medal {
                    note_zoom_factor(ctx);
                    ctx.set_zoom_factor(1.0);
                } else {
                    app_zoom(ctx, state, frame as f64 * 0.016);
                }
                z = ctx.zoom_factor();
            });
            z
        };
        let _ = run_step(0, 1440.0, false, &mut state);
        assert!((run_step(1, 1440.0, false, &mut state) - 1.25).abs() < 0.001);
        let _ = run_step(2, 1440.0, true, &mut state);
        let _ = run_step(3, 1440.0, false, &mut state);
        for f in 4..10 {
            assert!((run_step(f, 1440.0, false, &mut state) - 1.25).abs() < 0.001, "frame {f}");
        }
        let _ = run_step(10, 1080.0, false, &mut state);
        for f in 11..16 {
            assert!((run_step(f, 1080.0, false, &mut state) - 1.0).abs() < 0.001, "frame {f}");
        }
    }
}
