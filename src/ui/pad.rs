use super::*;
use egui::{LayerId, WidgetType};
use rewind::overlay::controller::{ControllerKind, ControllerState};

pub const STRIP_H: f32 = 40.0;
const FIRST_REPEAT_SECS: f64 = 0.32;
const NEXT_REPEAT_SECS: f64 = 0.11;
const TRIGGER_PRESS: f32 = 0.5;
const TRIGGER_RELEASE: f32 = 0.35;
const STICK_DEADZONE: f32 = 0.45;
const RING_GLIDE_SECS: f64 = 0.12;
const STRIP_SLIDE_SECS: f32 = 0.16;
const FULLSCREEN_HIDE_SECS: f64 = 2.0;
const TOOLTIP_DELAY_SECS: f64 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadGlyph {
    South,
    East,
    West,
    North,
    LbRb,
    LtRt,
    Single(usize),
    DpadAll,
    DpadLR,
    DpadLeft,
    RightStickUD,
    RightStickLR,
    RightStickPress,
    View,
    Menu,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PadAction {
    pub glyph: PadGlyph,
    pub label: String,
    pub hold: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetZone {
    TopBar,
    SettingsSidebar,
    Content,
    Modal,
}

#[derive(Debug, Clone)]
struct Target {
    id: Id,
    rect: Rect,
    visible_rect: Rect,
    layer: LayerId,
    zone: TargetZone,
    label: String,
    is_slider: bool,
    is_text: bool,
    is_selected: bool,
    settings_cat: Option<SettingsCategory>,
    icon_only: bool,
}

pub fn is_active(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(Id::new("pad_active")).unwrap_or(false))
}

pub fn reserved_bottom(state: &RewindUiState) -> f32 {
    if state.selected_clip_id.is_some() && state.modal_fullscreen {
        0.0
    } else {
        state.controller_nav.strip_height
    }
}

pub fn should_show_focus_tooltip(ctx: &egui::Context, id: Id, now_secs: f64) -> bool {
    if !is_active(ctx) {
        return false;
    }
    let focused = ctx.data(|d| d.get_temp::<Option<Id>>(Id::new("pad_focused_id")).flatten());
    let since = ctx.data(|d| d.get_temp::<f64>(Id::new("pad_focus_since")).unwrap_or(now_secs));
    focused == Some(id) && (now_secs - since) >= TOOLTIP_DELAY_SECS
}

pub fn register_card(state: &mut RewindUiState, id: Id, clip_id: i64, idx: usize) {
    state.controller_nav.cards.push(crate::state::ControllerCardSlot {
        id,
        clip_id,
        idx,
    });
}

pub fn clear_cards(state: &mut RewindUiState) {
    state.controller_nav.cards.clear();
}

fn is_excluded_id(id: Id) -> bool {
    let excluded = [
        Id::new("v1_progress"),
        Id::new("v1_ruler"),
        Id::new(("v1_trim", true)),
        Id::new(("v1_trim", false)),
        Id::new("v1_vol"),
        Id::new("player_vol"),
        Id::new("medal_vol_slider"),
        Id::new("win_min"),
        Id::new("win_max"),
        Id::new("win_close"),
        Id::new("v1_win_min"),
        Id::new("v1_win_max"),
        Id::new("v1_win_close"),
        Id::new(("v1_window", "Close")),
        Id::new(("v1_window", "Maximize")),
        Id::new(("v1_window", "Restore")),
        Id::new(("v1_window", "Minimize")),
        Id::new("v1_bar_drag"),
        Id::new("v1_video"),
        Id::new("pad_hint_strip"),
    ];
    excluded.contains(&id)
}

fn is_excluded_label(label: &str) -> bool {
    matches!(
        label,
        "Minimize"
            | "Maximize"
            | "Restore"
            | "Close"
            | "Close window"
            | "Minimieren"
            | "Maximieren"
            | "Schließen"
    )
}

fn visible_tabs(theme: UiTheme) -> &'static [NavTab] {
    match theme {
        UiTheme::Rewind => &[
            NavTab::Home,
            NavTab::AllClips,
            NavTab::Favorites,
            NavTab::Settings,
        ],
        UiTheme::RewindRefresh | UiTheme::Medal => &[
            NavTab::Home,
            NavTab::AllClips,
            NavTab::Favorites,
            NavTab::Folders,
            NavTab::Settings,
        ],
    }
}

fn top_bar_bottom(ctx: &egui::Context, state: &RewindUiState) -> f32 {
    let top = ctx.screen_rect().top();
    match state.snapshot.config.ui_theme {
        UiTheme::Rewind => top + 64.0,
        UiTheme::RewindRefresh => top + 48.0,
        UiTheme::Medal => top + 44.0,
    }
}

fn content_rect(ctx: &egui::Context, state: &RewindUiState) -> Rect {
    let screen = ctx.screen_rect();
    let top = top_bar_bottom(ctx, state);
    let bottom = (screen.bottom() - reserved_bottom(state)).max(top + 100.0);
    if state.active_tab == NavTab::Settings {
        if let Some(r) = ctx.data(|d| d.get_temp::<Rect>(Id::new("pad_settings_content_rect"))) {
            if r.is_positive() {
                return Rect::from_min_max(
                    Pos2::new(r.left(), r.top().max(top)),
                    Pos2::new(r.right().min(screen.right()), r.bottom().min(bottom)),
                );
            }
        }
        let left = match state.snapshot.config.ui_theme {
            UiTheme::Rewind => screen.left() + 260.0,
            UiTheme::RewindRefresh => screen.left() + 308.0,
            UiTheme::Medal => screen.left() + 320.0,
        };
        return Rect::from_min_max(Pos2::new(left, top), Pos2::new(screen.right(), bottom));
    }
    let left = match state.snapshot.config.ui_theme {
        UiTheme::Rewind => screen.left(),
        UiTheme::RewindRefresh => screen.left() + 58.0,
        UiTheme::Medal => screen.left() + 56.0,
    };
    Rect::from_min_max(Pos2::new(left, top), Pos2::new(screen.right(), bottom))
}

fn clear_settings_scroll(ctx: &egui::Context, state: &RewindUiState, cat: SettingsCategory) {
    let scroll_id = if state.snapshot.config.ui_theme == UiTheme::Medal {
        Id::new(("smooth_bounce_scroll", "settings_scroll"))
    } else {
        let page = v1::settings_page(cat).title;
        Id::new(("smooth_bounce_scroll", page))
    };
    ctx.data_mut(|d| d.remove::<BounceScrollState>(scroll_id));
}

fn reset_focus(ctx: &egui::Context, state: &mut RewindUiState, frames: u8) {
    state.controller_nav.focused_id = None;
    state.controller_nav.focus_rect = None;
    state.controller_nav.focus_ring_from = None;
    state.controller_nav.focus_ring_rect = None;
    state.controller_nav.focused_clip_idx = 0;
    state.controller_nav.return_stack.clear();
    state.controller_nav.preferred_x = None;
    state.controller_nav.pending_scroll_rect = None;
    state.controller_nav.pending_scroll_edge = None;
    state.controller_nav.focus_in_settings_list = false;
    state.controller_nav.focus_can_enter_sections = false;
    state.controller_nav.needs_initial_focus = true;
    state.controller_nav.needs_initial_focus_frames = frames;
    ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
    ctx.request_repaint();
}

fn is_modal_or_popup_open(ctx: &egui::Context, state: &RewindUiState) -> bool {
    state.clip_context_menu.is_some()
        || state.active_popup != ActivePopup::None
        || state.rename_modal_clip.is_some()
        || state.cloud_delete.is_some()
        || state.show_close_recording_notice
        || state.show_import_modal
        || state.edit_discard_prompt_open
        || state.trim_replace_confirm.is_some()
        || !state.snapshot.config.onboarding_completed
        || state.force_onboarding_preview
        || state.tour_step.is_some()
        || (!state.store_build
            && matches!(
                &state.update_status,
                UpdateStatus::Available(_)
                    | UpdateStatus::Downloading(_)
                    | UpdateStatus::Error(_, _)
            ))
        || v1::popup_was_open(ctx)
}

fn any_flyout_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(Id::new("v1_any_flyout_open")).unwrap_or(false))
}

fn chrome(ctx: &egui::Context, id: Id) -> bool {
    ctx.data(|d| d.get_temp::<bool>(id.with("pad_chrome")).unwrap_or(false))
}

pub(super) fn note_chrome(ctx: &egui::Context) {
    let ids = ctx.viewport(|v| {
        let widgets = &v.this_pass.widgets;
        widgets.get_layer(LayerId::background()).filter(|w| w.sense.focusable).map(|w| w.id).collect::<Vec<_>>()
    });
    ctx.data_mut(|d| {
        for id in ids {
            d.insert_temp(id.with("pad_chrome"), true);
        }
    });
}

fn collect_targets(ctx: &egui::Context, state: &RewindUiState) -> Vec<Target> {
    let screen = ctx.screen_rect();
    let max_w = screen.width() * 0.6;
    let max_h = screen.height() * 0.6;
    let modal_open = is_modal_or_popup_open(ctx, state);

    let mut raw: Vec<Target> = Vec::new();
    let mut top_order = Order::Background;
    let mut top_layer: Option<LayerId> = None;

    let mut snapshot: Vec<(LayerId, egui::WidgetRect)> = Vec::new();
    ctx.viewport(|v| {
        for layer_id in v.prev_pass.widgets.layer_ids() {
            for wrect in v.prev_pass.widgets.get_layer(layer_id) {
                if !wrect.enabled
                    || !wrect.sense.focusable
                    || !(wrect.sense.click || wrect.sense.drag)
                {
                    continue;
                }
                if is_excluded_id(wrect.id) {
                    continue;
                }
                snapshot.push((layer_id, *wrect));
            }
        }
    });

    let c_rect = content_rect(ctx, state);
    let in_settings_page = !modal_open
        && state.selected_clip_id.is_none()
        && state.active_tab == NavTab::Settings;
    let anim_folds = ctx
        .data(|d| d.get_temp::<Vec<Rect>>(Id::new("pad_animating_folds")))
        .unwrap_or_default();

    for (layer_id, wrect) in snapshot {
        let r = wrect.rect;
        let vis = wrect.interact_rect;
        if !r.is_finite() || r.width() < 8.0 || r.height() < 8.0 {
            continue;
        }
        if r.width() > max_w && r.height() > max_h {
            continue;
        }
        if layer_id.id == Id::new("pad_hint_strip")
        {
            continue;
        }
        if !anim_folds.is_empty() && anim_folds.iter().any(|fr| fr.contains(r.center())) {
            continue;
        }
        if vis.is_finite() && vis.width() >= 2.0 && vis.height() >= 2.0 {
            if let Some(hit_layer) = ctx.layer_id_at(vis.center()) {
                if hit_layer.order > layer_id.order && hit_layer.id != Id::new("pad_hint_strip") {
                    continue;
                }
            }
        }
        let is_top_bar_layer = chrome(ctx, wrect.id) || layer_id.id == Id::new("v1_top_bar")
            || layer_id.id == Id::new("v2_top_bar")
            || layer_id.id == Id::new("top_command_bar");
        let is_rail_layer =
            layer_id.id == Id::new("v2_rail") || layer_id.id == Id::new("nav_sidebar");
        if !modal_open && state.selected_clip_id.is_none() && is_rail_layer {
            continue;
        }

        let meta = ctx.data(|d| {
            d.get_temp::<(String, WidgetType, bool)>(wrect.id.with("pad_meta"))
        });
        let (label, wtype, _) = meta.unwrap_or_else(|| {
            let wt = if wrect.sense.drag && !wrect.sense.click {
                WidgetType::Slider
            } else {
                WidgetType::Button
            };
            (String::new(), wt, false)
        });
        if is_excluded_label(&label) {
            continue;
        }
        if modal_open
            && layer_id.order >= top_order
            && (layer_id.order > top_order || top_layer.is_none())
        {
            top_order = layer_id.order;
            top_layer = Some(layer_id);
        }
        let is_slider = (wrect.sense.drag && !wrect.sense.click) || wtype == WidgetType::Slider;
        let is_text = wtype == WidgetType::TextEdit
            || ctx.data(|d| d.get_temp::<egui::text_edit::TextEditState>(wrect.id).is_some());
        let is_selected = ctx
            .data(|d| d.get_temp::<bool>(wrect.id.with("pad_selected")))
            .unwrap_or(false);
        let settings_cat = ctx.data(|d| d.get_temp::<SettingsCategory>(wrect.id.with("pad_settings_cat")));
        let zone = if modal_open {
            TargetZone::Modal
        } else if is_top_bar_layer {
            TargetZone::TopBar
        } else if in_settings_page
            && (wrect.id == Id::new("v1_settings_search")
                || wrect.id == Id::new("medal_settings_search")
                || settings_cat.is_some()
                || r.center().x < c_rect.left() - 2.0)
        {
            TargetZone::SettingsSidebar
        } else {
            TargetZone::Content
        };
        let icon_only = !label.is_empty() && r.width() <= 46.0 && r.height() <= 46.0;
        raw.push(Target {
            id: wrect.id,
            rect: r,
            visible_rect: vis,
            layer: layer_id,
            zone,
            label,
            is_slider,
            is_text,
            is_selected,
            settings_cat,
            icon_only,
        });
    }

    if modal_open {
        if let Some(tl) = top_layer {
            raw.retain(|t| t.layer.order >= tl.order);
        }
    }


    let mut drop_ids: Vec<Id> = Vec::new();
    for t in &raw {
        let children: Vec<Id> = raw
            .iter()
            .filter(|other| other.zone == t.zone).map(|other| (other.id, other.rect))
            .filter(|&(oid, orect)| {
                oid != t.id
                    && t.rect.contains_rect(orect)
                    && (t.rect.width() > orect.width() + 1.0 || t.rect.height() > orect.height() + 1.0)
            })
            .map(|(oid, _)| oid)
            .collect();
        if (1..=3).contains(&children.len()) || state.controller_nav.cards.iter().any(|card| card.id == t.id) {
            drop_ids.extend(children);
        } else if children.len() > 3 {
            drop_ids.push(t.id);
        }
    }
    raw.retain(|t| !drop_ids.contains(&t.id));
    raw
}

fn same_row(a: Rect, b: Rect) -> bool {
    let overlap = a.bottom().min(b.bottom()) - a.top().max(b.top());
    let min_h = a.height().min(b.height()).max(1.0);
    overlap >= min_h * 0.5
}

fn group_rows(targets: &[Target]) -> Vec<Vec<usize>> {
    let mut order: Vec<usize> = (0..targets.len()).collect();
    order.sort_by(|&a, &b| {
        targets[a]
            .rect
            .center()
            .y
            .total_cmp(&targets[b].rect.center().y)
            .then_with(|| targets[a].rect.left().total_cmp(&targets[b].rect.left()))
    });
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for idx in order {
        let r = targets[idx].rect;
        if let Some(last_row) = rows.last_mut() {
            if last_row.iter().any(|&other| same_row(targets[other].rect, r)) {
                last_row.push(idx);
                continue;
            }
        }
        rows.push(vec![idx]);
    }
    for row in &mut rows {
        row.sort_by(|&a, &b| targets[a].rect.left().total_cmp(&targets[b].rect.left()));
    }
    rows
}

fn current_tab_target<'a>(ctx: &egui::Context, state: &RewindUiState, targets: &'a [Target]) -> Option<&'a Target> {
    if state.active_tab == NavTab::Settings {
        if let Some(tab) = targets.iter().find(|t| t.id == Id::new(("v2_rail","Settings"))
            || ctx.data(|d| d.get_temp::<bool>(t.id.with("pad_settings_tab")).unwrap_or(false))) {
            return Some(tab);
        }
    }
    if state.snapshot.config.ui_theme == UiTheme::Rewind {
        let label = match state.active_tab {
            NavTab::Home => "Home",
            NavTab::AllClips | NavTab::Folders => "Library",
            NavTab::Favorites => "Favorites",
            NavTab::Settings => "Settings",
        };
        let want_id = Id::new(("v1_tab", label));
        if let Some(t) = targets.iter().find(|t| t.id == want_id) {
            return Some(t);
        }
    }
    targets
        .iter()
        .filter(|t| t.zone == TargetZone::TopBar)
        .min_by(|a, b| a.rect.left().total_cmp(&b.rect.left()))
}

#[cfg(test)]
pub(super) fn page_rows(ctx: &egui::Context, state: &RewindUiState) -> Vec<Vec<Id>> {
    let targets: Vec<_> = collect_targets(ctx, state).into_iter().filter(|t| t.zone == TargetZone::Content).collect();
    group_rows(&targets).iter().map(|row| row.iter().map(|&i| targets[i].id).collect()).collect()
}

fn pick_in_row<'a>(targets: &'a [Target], row: &[usize], col_x: f32) -> &'a Target {
    if row.len() >= 2 {
        let selected: Vec<usize> = row
            .iter()
            .copied()
            .filter(|&idx| targets[idx].is_selected)
            .collect();
        if selected.len() == 1 {
            return &targets[selected[0]];
        }
    }
    let best_idx = *row
        .iter()
        .min_by(|&&a, &&b| {
            let da = (targets[a].rect.center().x - col_x).abs();
            let db = (targets[b].rect.center().x - col_x).abs();
            da.total_cmp(&db)
        })
        .unwrap();
    &targets[best_idx]
}

fn find_sidebar_cat(targets: &[Target], cat: SettingsCategory) -> Option<&Target> {
    let page_first = v1::settings_page(cat).categories[0];
    targets
        .iter()
        .find(|t| t.zone == TargetZone::SettingsSidebar && t.settings_cat == Some(cat))
        .or_else(|| {
            targets
                .iter()
                .find(|t| t.zone == TargetZone::SettingsSidebar && t.settings_cat == Some(page_first))
        })
        .or_else(|| targets.iter().find(|t| t.zone == TargetZone::SettingsSidebar && t.settings_cat.is_some()))
}

fn first_content_target(targets: &[Target], c_rect: Rect, visible_only: bool) -> Option<&Target> {
    let content: Vec<&Target> = targets
        .iter()
        .filter(|t| {
            t.zone == TargetZone::Content
                && (!visible_only || (t.rect.top() >= c_rect.top() - 2.0 && t.rect.top() < c_rect.bottom()))
        })
        .collect();
    if content.is_empty() {
        return None;
    }
    let min_top = content
        .iter()
        .map(|t| t.rect.top())
        .fold(f32::INFINITY, f32::min);
    let top_ref = content
        .iter()
        .find(|t| (t.rect.top() - min_top).abs() < 0.5)
        .copied()
        .unwrap_or(content[0]);
    let row: Vec<&Target> = content
        .into_iter()
        .filter(|t| same_row(t.rect, top_ref.rect))
        .collect();
    if row.len() >= 2 {
        let sel: Vec<&Target> = row.iter().copied().filter(|t| t.is_selected).collect();
        if sel.len() == 1 {
            return Some(sel[0]);
        }
    }
    row.into_iter()
        .min_by(|a, b| a.rect.left().total_cmp(&b.rect.left()))
}

fn pick_row_target<'a>(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    targets: &'a [Target],
    cur: &Target,
    dx: i8,
    dy: i8,
    modal_open: bool,
) -> Option<(&'a Target, Option<i8>)> {
    let c_rect = content_rect(ctx, state);
    let zone_targets: Vec<&Target> = targets.iter().filter(|t| t.zone == cur.zone).collect();
    let zone_owned: Vec<Target> = zone_targets.iter().map(|t| (*t).clone()).collect();
    let rows = group_rows(&zone_owned);
    let cur_pos = rows.iter().enumerate().find_map(|(ri, row)| {
        row.iter()
            .position(|&idx| zone_targets[idx].id == cur.id)
            .map(|ci| (ri, ci))
    })?;
    let (ri, ci) = cur_pos;

    if dx != 0 {
        state.controller_nav.preferred_x = None;
        let row = &rows[ri];
        if dx < 0 {
            if ci > 0 {
                return Some((zone_targets[row[ci - 1]], None));
            }
            if !modal_open
                && state.selected_clip_id.is_none()
                && state.active_tab == NavTab::Settings
                && cur.zone == TargetZone::Content
                && !cur.is_slider
            {
                if let Some(sb) = find_sidebar_cat(targets, state.settings_category) {
                    return Some((sb, None));
                }
            }
            return None;
        } else {
            if ci + 1 < row.len() {
                return Some((zone_targets[row[ci + 1]], None));
            }
            if !modal_open
                && state.selected_clip_id.is_none()
                && state.active_tab == NavTab::Settings
                && cur.zone == TargetZone::SettingsSidebar
            {
                if let Some(first) = first_content_target(targets, c_rect, false) {
                    return Some((first, Some(-1)));
                }
            }
            return None;
        }
    }

    if dy != 0 {
        if cur.zone == TargetZone::TopBar && dy > 0 {
            if state.active_tab == NavTab::Settings && state.controller_nav.focus_in_settings_list {
                let sb: Vec<&Target> = targets
                    .iter()
                    .filter(|t| t.zone == TargetZone::SettingsSidebar)
                    .collect();
                if let Some(top_sb) = sb.into_iter().min_by(|a, b| a.rect.top().total_cmp(&b.rect.top())) {
                    return Some((top_sb, Some(-1)));
                }
            }
            if let Some(first) = first_content_target(targets, c_rect, false) {
                state.controller_nav.preferred_x = Some(first.rect.center().x);
                return Some((first, Some(-1)));
            }
            return None;
        }

        if dy < 0 && ri == 0 {
            if !modal_open
                && state.selected_clip_id.is_none()
                && matches!(cur.zone, TargetZone::Content | TargetZone::SettingsSidebar)
            {
                if let Some(tab_t) = current_tab_target(ctx, state, targets) {
                    state.controller_nav.preferred_x = Some(tab_t.rect.center().x);
                    return Some((tab_t, None));
                }
            }
            return None;
        }

        let target_ri = if dy < 0 {
            ri - 1
        } else {
            if ri + 1 >= rows.len() {
                return None;
            }
            ri + 1
        };

        let target_row = &rows[target_ri];
        let col_x = state
            .controller_nav
            .preferred_x
            .unwrap_or_else(|| cur.rect.center().x);
        state.controller_nav.preferred_x = Some(col_x);
        let chosen = pick_in_row(&zone_owned, target_row, col_x);
        let real = targets.iter().find(|t| t.id == chosen.id)?;
        let edge = if matches!(cur.zone, TargetZone::Content | TargetZone::SettingsSidebar) {
            if target_ri == 0 {
                Some(-1)
            } else if target_ri + 1 == rows.len() {
                Some(1)
            } else {
                None
            }
        } else {
            None
        };
        return Some((real, edge));
    }

    None
}

fn pick_safe_dialog_target(targets: &[Target]) -> Option<&Target> {
    let safe_words = [
        "Cancel",
        "Keep editing",
        "Keep Editing",
        "No",
        "Dismiss",
        "Close",
        "Back",
        "Abbrechen",
        "Weiter bearbeiten",
        "Ακύρωση",
    ];
    if let Some(t) = targets.iter().find(|t| {
        safe_words
            .iter()
            .any(|w| t.label.eq_ignore_ascii_case(w))
    }) {
        return Some(t);
    }
    targets.first()
}

fn pick_initial_target<'a>(
    ctx: &egui::Context,
    state: &RewindUiState,
    targets: &'a [Target],
    modal_open: bool,
) -> Option<&'a Target> {
    if modal_open {
        if state.edit_discard_prompt_open || state.trim_replace_confirm.is_some() || state.bulk_delete_confirm || state.cloud_delete.is_some() {
            return pick_safe_dialog_target(targets);
        }
        return targets.first();
    }
    let c_rect = content_rect(ctx, state);
    if matches!(state.active_tab, NavTab::Home | NavTab::AllClips | NavTab::Favorites) {
        if let Some(slot) = state.controller_nav.cards.first() {
            if let Some(t) = targets.iter().find(|t| t.id == slot.id) {
                return Some(t);
            }
        }
    }
    first_content_target(targets, c_rect, true)
        .or_else(|| first_content_target(targets, c_rect, false))
        .or_else(|| targets.first())
}

fn push_key(ctx: &egui::Context, state: &mut RewindUiState, key: Key, pressed: bool) {
    state.controller_nav.synthetic_keys = true;
    ctx.input_mut(|i| {
        if pressed {
            i.keys_down.insert(key);
        } else {
            i.keys_down.remove(&key);
        }
        i.events.push(egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
    });
}

fn release_held_enter(ctx: &egui::Context, state: &mut RewindUiState) {
    if state.controller_nav.holding_enter {
        state.controller_nav.holding_enter = false;
        push_key(ctx, state, Key::Enter, false);
    }
}

fn settings_sections_for_theme(state: &RewindUiState) -> Vec<SettingsCategory> {
    if state.snapshot.config.ui_theme == UiTheme::Medal {
        let mut all = SettingsCategory::ALL.to_vec();
        if state.store_build {
            all.retain(|c| *c != SettingsCategory::Updates);
        }
        all
    } else {
        let mut out = Vec::new();
        for p in v1::PAGES.iter() {
            for &cat in p.categories {
                if state.store_build && cat == SettingsCategory::Updates {
                    continue;
                }
                if !out.contains(&cat) {
                    out.push(cat);
                }
            }
        }
        out
    }
}

fn set_focus(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    target: &Target,
    now_secs: f64,
    snap: bool,
    scroll_edge: Option<i8>,
) {
    let changed = state.controller_nav.focused_id != Some(target.id);
    if changed {
        state.controller_nav.focus_ring_from = if snap {
            None
        } else {
            state.controller_nav.focus_ring_rect
        };
        state.controller_nav.focus_ring_at = now_secs;
        state.controller_nav.focus_ring_fade_at = if snap { now_secs } else { 0.0 };
        state.controller_nav.focused_id = Some(target.id);
        state.controller_nav.focus_since_secs = now_secs;
        if snap {
            state.controller_nav.focus_ring_rect = Some(target.rect);
        }
        let screen = ctx.screen_rect();
        let top_b = top_bar_bottom(ctx, state);
        let usable_bottom = screen.bottom() - reserved_bottom(state) - 24.0;
        if target.zone == TargetZone::Modal || scroll_edge.is_some()
            || target.rect.top() < top_b + 24.0
            || target.rect.bottom() > usable_bottom
        {
            state.controller_nav.pending_scroll_rect = Some(target.rect);
            state.controller_nav.pending_scroll_edge = scroll_edge;
        }
    }
    state.controller_nav.focus_rect = Some(target.rect);
    if target.zone == TargetZone::SettingsSidebar {
        state.controller_nav.focus_in_settings_list = true;
    } else if target.zone == TargetZone::Content {
        state.controller_nav.focus_in_settings_list = false;
    }
    state.controller_nav.focus_label = if target.icon_only {
        target.label.clone()
    } else {
        String::new()
    };
    if !target.is_text || state.controller_nav.editing_text {
        ctx.memory_mut(|m| m.request_focus(target.id));
    }
}

fn focused_card(state: &RewindUiState) -> Option<crate::state::ControllerCardSlot> {
    let fid = state.controller_nav.focused_id?;
    state.controller_nav.cards.iter().copied().find(|c| c.id == fid)
}

fn open_clip_options_at_card(ctx: &egui::Context, state: &mut RewindUiState, clip_id: i64, rect: Rect) {
    if let Some(fid) = state.controller_nav.focused_id {
        state.controller_nav.return_stack.push(fid);
    }
    let pos = rect.center();
    state.clip_context_menu = Some((clip_id, pos));
    if state.snapshot.config.ui_theme == UiTheme::Medal {
        ctx.data_mut(|d| d.insert_temp(Id::new("ctx_menu_opened_frame"), true));
    } else {
        v1::open_clip_menu(ctx);
    }
}

fn touch_player_hud(ctx: &egui::Context, clip_id: i64, now_secs: f64) {
    ctx.data_mut(|d| {
        d.insert_temp(Id::new("v1_controls_used"), now_secs);
        d.insert_temp(Id::new(("player_hud_active", clip_id)), now_secs);
    });
}

fn clear_pad_scrub(ctx: &egui::Context, clip_id: i64, pos_secs: f32) {
    let scrub_id = Id::new(("pad_scrub_active", clip_id));
    if ctx.data(|d| d.get_temp::<bool>(scrub_id)).unwrap_or(false) {
        ctx.data_mut(|d| {
            d.insert_temp(scrub_id, false);
            d.insert_temp(Id::new(("pad_scrub_released", clip_id)), Some(pos_secs));
        });
    }
}

fn handle_player_or_editor_input(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    pad: ControllerState,
    rising: u16,
    lt_rising: bool,
    rt_rising: bool,
    dir_fire: (i8, i8),
    dt: f32,
    now_secs: f64,
) -> bool {
    let Some(clip_id) = state.selected_clip_id else {
        return false;
    };
    let Some(clip) = state.snapshot.clips.iter().find(|c| c.id == clip_id).cloned() else {
        return false;
    };
    let dur = clip.duration_secs.max(0.5);
    let in_editor = state.modal_editor_open;

    if state.controller_nav.player_controls_focus {
        clear_pad_scrub(ctx, clip_id, state.player_pos_secs.clamp(0.0, dur));
        if rising != 0 || lt_rising || rt_rising || dir_fire != (0, 0) {
            touch_player_hud(ctx, clip_id, now_secs);
        }
        if (rising & ControllerState::EAST) != 0 {
            state.controller_nav.player_controls_focus = false;
            return true;
        }
        return false;
    }

    if (rising & ControllerState::SOUTH) != 0 {
        clear_pad_scrub(ctx, clip_id, state.player_pos_secs.clamp(0.0, dur));
        state.player_playing = !state.player_playing;
        if let Some(dec) = &state.decoder {
            dec.set_playing(state.player_playing);
        }
        touch_player_hud(ctx, clip_id, now_secs);
        return true;
    }
    if (rising & ControllerState::EAST) != 0 {
        clear_pad_scrub(ctx, clip_id, state.player_pos_secs.clamp(0.0, dur));
        if state.modal_fullscreen {
            state.modal_fullscreen = false;
            touch_player_hud(ctx, clip_id, now_secs);
        } else if in_editor {
            if state.snapshot.config.ui_theme == UiTheme::Medal {
                if state.has_unsaved_clip_edits() {
                    state.edit_discard_prompt_open = true;
                } else {
                    state.modal_editor_open = false;
                }
            } else {
                v1::leave_clip(ctx, state, v1::Leave::Player);
            }
        } else if state.snapshot.config.ui_theme == UiTheme::Medal {
            if state.has_unsaved_clip_edits() {
                state.edit_discard_prompt_open = true;
            } else {
                state.close_clip_modal();
            }
        } else {
            v1::leave_clip(ctx, state, v1::Leave::Close(None));
        }
        return true;
    }
    if dir_fire.1 > 0 {
        clear_pad_scrub(ctx, clip_id, state.player_pos_secs.clamp(0.0, dur));
        state.controller_nav.player_controls_focus = true;
        touch_player_hud(ctx, clip_id, now_secs);
        return true;
    }
    let scrub_id = Id::new(("pad_scrub_active", clip_id));
    if pad.rx.abs() > 0.12 {
        let speed = pad.rx.abs().powf(1.6) * 20.0 * pad.rx.signum();
        let target = (state.player_pos_secs + speed * dt).clamp(0.0, dur);
        state.player_pos_secs = target;
        ctx.data_mut(|d| {
            d.insert_temp(scrub_id, true);
        });
        touch_player_hud(ctx, clip_id, now_secs);
        if let Some(dec) = &state.decoder {
            dec.seek_to(target as f64, rewind::player::SeekKind::Scrub);
        }
        return true;
    }
    clear_pad_scrub(ctx, clip_id, state.player_pos_secs.clamp(0.0, dur));

    if in_editor {
        if dir_fire.0 != 0 {
            let fps = if clip.fps > 0 { clip.fps as f32 } else { 60.0 };
            let step = dir_fire.0 as f32 / fps;
            let target = (state.player_pos_secs + step).clamp(0.0, dur);
            state.player_pos_secs = target;
            touch_player_hud(ctx, clip_id, now_secs);
            if let Some(dec) = &state.decoder {
                dec.seek_to(target as f64, rewind::player::SeekKind::Exact);
            }
            return true;
        }
        if (rising & (ControllerState::LB | ControllerState::RB)) != 0 {
            let step = if (rising & ControllerState::RB) != 0 { 1.0 } else { -1.0 };
            let target = (state.player_pos_secs + step).clamp(0.0, dur);
            state.player_pos_secs = target;
            touch_player_hud(ctx, clip_id, now_secs);
            if let Some(dec) = &state.decoder {
                dec.seek_to(target as f64, rewind::player::SeekKind::Exact);
            }
            return true;
        }
        if lt_rising {
            let at = state.player_pos_secs.clamp(0.0, (state.trim_end_secs - 0.2).max(0.0));
            state.trim_start_secs = at;
            state.edit_selected_vid_seg = None;
            state.edit_selected_aud_seg = None;
            touch_player_hud(ctx, clip_id, now_secs);
            return true;
        }
        if rt_rising {
            let at = state.player_pos_secs.clamp((state.trim_start_secs + 0.2).min(dur), dur);
            state.trim_end_secs = at;
            state.edit_selected_vid_seg = None;
            state.edit_selected_aud_seg = None;
            touch_player_hud(ctx, clip_id, now_secs);
            return true;
        }
        if (rising & ControllerState::WEST) != 0 {
            let segments = compute_timeline_segments(
                state.trim_start_secs,
                state.trim_end_secs,
                &state.edit_cut_ranges,
                &state.edit_split_points,
            );
            let at = state.player_pos_secs.clamp(0.0, dur);
            if segments.iter().any(|&(s, e)| at > s + 0.15 && at < e - 0.15) {
                state.edit_split_points.push(at);
                state.edit_selected_vid_seg = None;
                state.edit_selected_aud_seg = None;
            }
            touch_player_hud(ctx, clip_id, now_secs);
            return true;
        }
        if (rising & ControllerState::NORTH) != 0 {
            let segments = compute_timeline_segments(
                state.trim_start_secs,
                state.trim_end_secs,
                &state.edit_cut_ranges,
                &state.edit_split_points,
            );
            let at = state.player_pos_secs.clamp(0.0, dur);
            if let Some(sel) = state.edit_selected_vid_seg {
                if segments.len() > 1 {
                    state.edit_cut_ranges.push(sel);
                    state.edit_selected_vid_seg = None;
                }
            } else if let Some(&seg) = segments.iter().find(|&&(s, e)| at >= s && at <= e) {
                state.edit_selected_vid_seg = Some(seg);
            }
            touch_player_hud(ctx, clip_id, now_secs);
            return true;
        }
        if (rising & ControllerState::START) != 0 {
            state.controller_nav.player_controls_focus = true;
            touch_player_hud(ctx, clip_id, now_secs);
            return true;
        }
        return true;
    }

    if (rising & ControllerState::WEST) != 0 && state.snapshot.config.clip_editor_enabled {
        state.modal_editor_open = true;
        touch_player_hud(ctx, clip_id, now_secs);
        return true;
    }
    if (rising & ControllerState::NORTH) != 0 {
        state.dispatch_ipc(IpcRequest::ToggleFavorite { id: clip_id }, now_secs);
        touch_player_hud(ctx, clip_id, now_secs);
        return true;
    }
    if (rising & ControllerState::BACK) != 0 {
        state.toggle_player_bookmark(clip_id, state.player_pos_secs, now_secs);
        touch_player_hud(ctx, clip_id, now_secs);
        return true;
    }
    if (rising & ControllerState::R3) != 0 {
        state.modal_fullscreen = !state.modal_fullscreen;
        touch_player_hud(ctx, clip_id, now_secs);
        return true;
    }
    if (rising & ControllerState::START) != 0 {
        state.controller_nav.player_controls_focus = true;
        touch_player_hud(ctx, clip_id, now_secs);
        return true;
    }
    if (rising & (ControllerState::LB | ControllerState::RB)) != 0 {
        let clips = state.filtered_clips_arc();
        let mut active_id = clip_id;
        if let Some(pos) = clips.iter().position(|c| c.id == clip_id) {
            let step: isize = if (rising & ControllerState::RB) != 0 { 1 } else { -1 };
            let mut i = pos as isize + step;
            while i >= 0 && (i as usize) < clips.len() {
                if !clips[i as usize].cloud_local_deleted {
                    let target_id = clips[i as usize].id;
                    let has_edits = state.has_unsaved_clip_edits();
                    let _ = try_nav_clip_id(ctx, state, target_id, now_secs, has_edits);
                    state.controller_nav.focused_clip_idx = i as usize;
                    state.controller_nav.scroll_to_focused = true;
                    active_id = state.selected_clip_id.unwrap_or(target_id);
                    break;
                }
                i += step;
            }
        }
        touch_player_hud(ctx, active_id, now_secs);
        return true;
    }
    if dir_fire.0 != 0 {
        let delta = dir_fire.0 as f32 * 5.0;
        let target = (state.player_pos_secs + delta).clamp(0.0, dur);
        state.player_pos_secs = target;
        touch_player_hud(ctx, clip_id, now_secs);
        if let Some(dec) = &state.decoder {
            dec.seek_to(target as f64, rewind::player::SeekKind::Exact);
        }
        return true;
    }
    if (lt_rising || rt_rising) && !clip.markers.is_empty() {
        let cur = state.player_pos_secs;
        let target = if rt_rising {
            clip.markers
                .iter()
                .map(|m| m.time_secs)
                .filter(|&t| t > cur + 0.3)
                .min_by(|a, b| a.total_cmp(b))
        } else {
            clip.markers
                .iter()
                .map(|m| m.time_secs)
                .filter(|&t| t < cur - 0.3)
                .max_by(|a, b| a.total_cmp(b))
        };
        if let Some(t) = target {
            state.seek_to_marker(t, dur);
        }
        touch_player_hud(ctx, clip_id, now_secs);
        return true;
    }
    true
}

fn filter_shortcuts(
    input: &mut crate::state::PadBindingInput,
    keys: &rewind::controller_hotkeys::Bindings,
    held: u16,
    latch: u16,
) -> (u16, u16) {
    use rewind::controller_hotkeys::ACTIONS;
    let prev = input.held;
    input.held = held;
    let mut delayed = 0;
    let mut consumed = input.suppressed;
    for action in ACTIONS {
        let c = keys.get(action);
        let mask = c.mask();
        if mask == 0 {
            continue;
        }
        let prefix = if action == RebindTarget::ToggleApp {
            mask
        } else {
            mask ^ c.last()
        };
        delayed |= prefix;
        if (held | latch) & mask == mask || (prev & prefix != 0 && latch & mask != 0) {
            consumed |= (held | latch | prev) & mask;
        }
    }
    input.suppressed = held & consumed;
    let released = ((prev | latch) & !held) & delayed & !consumed;
    let allow = !(consumed | delayed);
    (held & allow, (latch & allow) | released)
}

fn capture_shortcut(ctx: &egui::Context, state: &mut RewindUiState, held: u16, now: f64) {
    use rewind::controller_hotkeys::Combo;
    let target = state.rebind_target;
    let input = &mut state.controller_nav.binding;
    let prev = input.held;
    input.held = held;
    input.suppressed = held;
    if input.waiting {
        input.waiting = held != 0;
        return;
    }
    let pressed = held & !prev;
    if pressed != 0 {
        state.controller_nav.active = true;
        input.error.clear();
        for n in 0..16 {
            let bit = 1 << n;
            if pressed & bit != 0 && !input.chord.contains(&bit) {
                input.chord.push(bit);
            }
        }
    }
    if held != 0 || input.chord.is_empty() {
        return;
    }
    let chord = std::mem::take(&mut input.chord);
    if chord == [ControllerState::EAST] {
        state.rebind_target = RebindTarget::None;
        ctx.data_mut(|d| d.remove::<(RebindTarget, f64)>(Id::new("v1_hotkey_screen")));
        return;
    }
    let mut combo = Combo::default();
    if chord != [ControllerState::NORTH] {
        if chord.len() > 3 || (chord.len() == 1 && target != RebindTarget::PushToTalk) {
            input.error = tr_ui(if chord.len() > 3 {
                "Use at most 3 buttons together"
            } else {
                "Use at least 2 buttons together"
            })
            .to_owned();
            return;
        }
        combo.0[..chord.len()].copy_from_slice(&chord);
    }
    if let Err(other) = state.snapshot.config.controller_hotkeys.set(target, combo) {
        input.error = format!("{}: {}", tr_ui("Also bound to"), tr_ui(other.title()));
        return;
    }
    state.rebind_target = RebindTarget::None;
    state.push_config_update(now);
}

pub fn process_frame(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    focused: bool,
    polled: Option<(ControllerState, u16)>,
    now_secs: f64,
) {
    if !state.controller_nav.wake_registered {
        state.controller_nav.wake_registered = true;
        let wake_ctx = ctx.clone();
        rewind::overlay::controller::register_wake_callback(move || {
            wake_ctx.request_repaint();
        });
    }

    let dt = if state.controller_nav.last_frame_secs > 0.0 {
        (now_secs - state.controller_nav.last_frame_secs).clamp(0.001, 0.05) as f32
    } else {
        1.0 / 60.0
    };
    state.controller_nav.last_frame_secs = now_secs;

    let synth = std::mem::take(&mut state.controller_nav.synthetic_keys);
    let last_ptr = state.controller_nav.last_pointer_pos;
    let (user_mouse_or_kb, new_ptr) = ctx.input(|i| {
        let mut moved_ptr: Option<Pos2> = None;
        let mut mouse_woke = i.pointer.any_pressed();
        for e in &i.events {
            match e {
                egui::Event::PointerMoved(p) => {
                    moved_ptr = Some(*p);
                    if last_ptr != Some(*p) {
                        mouse_woke = true;
                    }
                }
                egui::Event::PointerButton { pressed: true, .. } => {
                    mouse_woke = true;
                }
                egui::Event::Key { pressed: true, .. } if !synth => {
                    mouse_woke = true;
                }
                _ => {}
            }
        }
        if !state.controller_nav.active && i.pointer.delta().length_sq() > 16.0 {
            mouse_woke = true;
        }
        (mouse_woke, moved_ptr.or_else(|| i.pointer.hover_pos()))
    });
    if let Some(p) = new_ptr {
        state.controller_nav.last_pointer_pos = Some(p);
    }
    if user_mouse_or_kb && !state.controller_nav.editing_text {
        state.controller_nav.active = false;
        release_held_enter(ctx, state);
        if let Some(cid) = state.selected_clip_id {
            clear_pad_scrub(ctx, cid, state.player_pos_secs);
        }
    }

    let now_connected = polled.is_some();
    if state.controller_nav.seen_initial_poll && !state.controller_nav.connected && now_connected {
        let lang = state.snapshot.config.language;
        state.status_banner = Some((
            rewind::i18n::tr_dyn(lang, "Controller connected").to_owned(),
            now_secs + 3.0,
        ));
    }
    if state.controller_nav.connected && !now_connected {
        state.controller_nav.active = false;
        state.controller_nav.editing_text = false;
        release_held_enter(ctx, state);
        if let Some(cid) = state.selected_clip_id {
            clear_pad_scrub(ctx, cid, state.player_pos_secs);
        }
    }
    state.controller_nav.connected = now_connected;
    state.controller_nav.seen_initial_poll = true;

    if polled.is_none() || !focused {
        let input=&mut state.controller_nav.binding;
        input.chord.clear();
        input.held=0;
        input.suppressed=0;
        input.waiting=true;
    }
    if !focused {
        state.controller_nav.was_focused = false;
        release_held_enter(ctx, state);
        if let Some(cid) = state.selected_clip_id {
            clear_pad_scrub(ctx, cid, state.player_pos_secs);
        }
        if let Some((pad, _)) = polled {
            state.controller_nav.prev_buttons = pad.buttons;
            state.controller_nav.prev_lt = pad.lt > TRIGGER_PRESS;
            state.controller_nav.prev_rt = pad.rt > TRIGGER_PRESS;
        }
        sync_ctx_flags(ctx, state, now_secs);
        return;
    }

    let was_focused = state.controller_nav.was_focused;
    state.controller_nav.was_focused = true;

    if let Some((mut pad, latched_rising)) = polled {
        let input=&mut state.controller_nav.binding;
        let held=rewind::controller_hotkeys::buttons(pad.buttons,pad.lt,pad.rt,input.held);
        if state.rebind_target!=RebindTarget::None {
            state.controller_nav.kind=pad.kind;
            state.controller_nav.is_ps4=pad.is_ps4;
            capture_shortcut(ctx,state,held | latched_rising,now_secs);
            sync_ctx_flags(ctx,state,now_secs);
            return;
        }
        input.waiting=true;
        input.chord.clear();
        input.error.clear();
        if !was_focused {
            input.suppressed=held;
            input.held=held;
            let open = state.snapshot.config.controller_hotkeys.get(RebindTarget::ToggleApp).mask();
            if open != 0 && held & open == open {
                state.controller_nav.active = true;
                state.controller_nav.kind = pad.kind;
                state.controller_nav.is_ps4 = pad.is_ps4;
            }
            state.controller_nav.prev_buttons = pad.buttons;
            state.controller_nav.prev_lt = pad.lt > TRIGGER_PRESS;
            state.controller_nav.prev_rt = pad.rt > TRIGGER_PRESS;
            sync_ctx_flags(ctx, state, now_secs);
            return;
        }

        let activity=(held & !input.held) | latched_rising;
        let (visible, edges)=filter_shortcuts(input,&state.snapshot.config.controller_hotkeys,held,latched_rising);
        pad.buttons=visible & 0x3fff;
        if visible & (1<<14)==0 {pad.lt=0.0;}
        if visible & (1<<15)==0 {pad.rt=0.0;}
        let rising = edges | (pad.buttons & !state.controller_nav.prev_buttons);
        let south_held = pad.pressed(ControllerState::SOUTH);
        state.controller_nav.prev_buttons = pad.buttons;

        let lt_now = if state.controller_nav.prev_lt {
            pad.lt >= TRIGGER_RELEASE
        } else {
            pad.lt > TRIGGER_PRESS
        };
        let rt_now = if state.controller_nav.prev_rt {
            pad.rt >= TRIGGER_RELEASE
        } else {
            pad.rt > TRIGGER_PRESS
        };
        let lt_rising = edges & (1<<14)!=0 || lt_now && !state.controller_nav.prev_lt;
        let rt_rising = edges & (1<<15)!=0 || rt_now && !state.controller_nav.prev_rt;
        state.controller_nav.prev_lt = lt_now;
        state.controller_nav.prev_rt = rt_now;

        let raw_dx: i8 = if pad.pressed(ControllerState::RIGHT)
            || (rising & ControllerState::RIGHT) != 0
            || pad.lx > STICK_DEADZONE
        {
            1
        } else if pad.pressed(ControllerState::LEFT)
            || (rising & ControllerState::LEFT) != 0
            || pad.lx < -STICK_DEADZONE
        {
            -1
        } else {
            0
        };
        let dx = if rtl::active() { -raw_dx } else { raw_dx };
        let dy: i8 = if pad.pressed(ControllerState::DOWN)
            || (rising & ControllerState::DOWN) != 0
            || pad.ly < -STICK_DEADZONE
        {
            1
        } else if pad.pressed(ControllerState::UP)
            || (rising & ControllerState::UP) != 0
            || pad.ly > STICK_DEADZONE
        {
            -1
        } else {
            0
        };

        let dir_now = (dx, dy);
        let dir_fire = if dir_now == (0, 0) {
            state.controller_nav.prev_dir = (0, 0);
            state.controller_nav.dir_repeating = false;
            (0, 0)
        } else if dir_now != state.controller_nav.prev_dir {
            state.controller_nav.prev_dir = dir_now;
            state.controller_nav.last_dir_secs = now_secs;
            state.controller_nav.dir_repeating = false;
            dir_now
        } else {
            let wait = if state.controller_nav.dir_repeating {
                NEXT_REPEAT_SECS
            } else {
                FIRST_REPEAT_SECS
            };
            if now_secs - state.controller_nav.last_dir_secs >= wait {
                state.controller_nav.last_dir_secs = now_secs;
                state.controller_nav.dir_repeating = true;
                dir_now
            } else {
                (0, 0)
            }
        };

        let stick_held = dir_now != (0, 0)
            || lt_now
            || rt_now
            || pad.rx.abs() > 0.12
            || pad.ry.abs() > 0.12
            || south_held;
        let any_activity = !user_mouse_or_kb && (activity != 0 || rising != 0 || lt_rising || rt_rising || stick_held);
        if any_activity {
            state.controller_nav.active = true;
            state.controller_nav.kind = pad.kind;
            state.controller_nav.is_ps4 = pad.is_ps4;
            state.controller_nav.last_input_secs = now_secs;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(if stick_held {
            16
        } else {
            1000
        }));

        if !south_held {
            release_held_enter(ctx, state);
        } else if state.controller_nav.holding_enter {
            state.controller_nav.synthetic_keys = true;
            ctx.input_mut(|i| {
                i.keys_down.insert(Key::Enter);
            });
        }

        if state.controller_nav.active {
            if state.controller_nav.editing_text {
                if (rising & ControllerState::EAST) != 0 {
                    state.controller_nav.editing_text = false;
                    if let Some(id) = state.controller_nav.focused_id {
                        ctx.memory_mut(|m| m.surrender_focus(id));
                    }
                }
                sync_ctx_flags(ctx, state, now_secs);
                return;
            }

            if any_flyout_open(ctx) {
                if dir_fire.1 < 0 {
                    push_key(ctx, state, Key::ArrowUp, true);
                } else if dir_fire.1 > 0 {
                    push_key(ctx, state, Key::ArrowDown, true);
                } else if (rising & ControllerState::SOUTH) != 0 {
                    push_key(ctx, state, Key::Enter, true);
                } else if (rising & ControllerState::EAST) != 0 {
                    push_key(ctx, state, Key::Escape, true);
                }
                sync_ctx_flags(ctx, state, now_secs);
                return;
            }

            let modal_open = is_modal_or_popup_open(ctx, state);
            if modal_open && !state.controller_nav.modal_was_open {
                if let Some(fid) = state.controller_nav.focused_id {
                    state.controller_nav.return_stack.push(fid);
                }
            } else if !modal_open && state.controller_nav.modal_was_open {
                if let Some(prev) = state.controller_nav.return_stack.pop() {
                    state.controller_nav.focused_id = Some(prev);
                }
            }
            state.controller_nav.modal_was_open = modal_open;

            if state.selected_clip_id.is_some()
                && !modal_open
                && handle_player_or_editor_input(
                    ctx, state, pad, rising, lt_rising, rt_rising, dir_fire, dt, now_secs,
                )
            {
                sync_ctx_flags(ctx, state, now_secs);
                return;
            }

            if pad.ry.abs() > 0.15 && state.selected_clip_id.is_none() {
                state.controller_nav.pending_scroll_delta += pad.ry * 720.0 * dt;
            }

            if !modal_open && state.selected_clip_id.is_none() {
                let tabs = visible_tabs(state.snapshot.config.ui_theme);
                if (rising & (ControllerState::LB | ControllerState::RB)) != 0 {
                    let rb = (rising & ControllerState::RB) != 0;
                    let next_tab = match tabs.iter().position(|&t| t == state.active_tab) {
                        Some(cur) => {
                            if rb {
                                tabs[(cur + 1) % tabs.len()]
                            } else {
                                tabs[(cur + tabs.len() - 1) % tabs.len()]
                            }
                        }
                        None => {
                            if rb {
                                tabs[0]
                            } else {
                                tabs[tabs.len() - 1]
                            }
                        }
                    };
                    state.navigate(next_tab);
                    if next_tab == NavTab::Settings {
                        clear_settings_scroll(ctx, state, state.settings_category);
                    }
                    reset_focus(ctx, state, 1);
                    sync_ctx_flags(ctx, state, now_secs);
                    return;
                }
                if (rising & ControllerState::START) != 0 {
                    if state.active_tab == NavTab::Settings {
                        state.navigate(NavTab::Home);
                    } else {
                        state.navigate(NavTab::Settings);
                        clear_settings_scroll(ctx, state, state.settings_category);
                    }
                    reset_focus(ctx, state, 1);
                    sync_ctx_flags(ctx, state, now_secs);
                    return;
                }
                if state.active_tab == NavTab::Settings && (lt_rising || rt_rising) {
                    let was_in_list = state.controller_nav.focus_in_settings_list;
                    let sections = settings_sections_for_theme(state);
                    if !sections.is_empty() {
                        let prev_cat = state.settings_category;
                        let cur = sections
                            .iter()
                            .position(|&c| c == prev_cat)
                            .unwrap_or(0);
                        let next = if rt_rising {
                            (cur + 1) % sections.len()
                        } else {
                            (cur + sections.len() - 1) % sections.len()
                        };
                        let next_cat = sections[next];
                        state.settings_category = next_cat;
                        state.settings_search.clear();
                        let prev_page = v1::settings_page(prev_cat).title;
                        let next_page = v1::settings_page(next_cat).title;
                        if was_in_list {
                            clear_settings_scroll(ctx, state, next_cat);
                            let targets = collect_targets(ctx, state);
                            if let Some(sb) = find_sidebar_cat(&targets, next_cat) {
                                set_focus(ctx, state, sb, now_secs, false, None);
                            }
                        } else if prev_page == next_page {
                            v1::jump_to(ctx, next_cat);
                            reset_focus(ctx, state, 2);
                        } else {
                            clear_settings_scroll(ctx, state, next_cat);
                            reset_focus(ctx, state, 1);
                        }
                    }
                    sync_ctx_flags(ctx, state, now_secs);
                    return;
                }
            }

            if state.controller_nav.needs_initial_focus {
                if state.controller_nav.needs_initial_focus_frames > 0 {
                    state.controller_nav.needs_initial_focus_frames -= 1;
                    ctx.request_repaint();
                    sync_ctx_flags(ctx, state, now_secs);
                    return;
                }
                let targets = collect_targets(ctx, state);
                if let Some(init) = pick_initial_target(ctx, state, &targets, modal_open) {
                    set_focus(ctx, state, init, now_secs, true, None);
                    state.controller_nav.needs_initial_focus = false;
                } else {
                    ctx.request_repaint();
                }
                sync_ctx_flags(ctx, state, now_secs);
                return;
            }

            let targets = collect_targets(ctx, state);
            let cur_target = state
                .controller_nav
                .focused_id
                .and_then(|id| targets.iter().find(|t| t.id == id))
                .or_else(|| {
                    state.controller_nav.focus_rect.and_then(|prev_r| {
                        let c = prev_r.center();
                        targets.iter().min_by(|a, b| {
                            a.rect
                                .center()
                                .distance_sq(c)
                                .total_cmp(&b.rect.center().distance_sq(c))
                        })
                    })
                })
                .or_else(|| pick_initial_target(ctx, state, &targets, modal_open))
                .cloned();

            if let Some(cur) = &cur_target {
                let c_rect = content_rect(ctx, state);
                let scrolled_out = !modal_open
                    && state.selected_clip_id.is_none()
                    && cur.zone == TargetZone::Content
                    && (cur.rect.bottom() < c_rect.top() || cur.rect.top() > c_rect.bottom());
                if scrolled_out && dir_fire != (0, 0) {
                    let visible = targets.iter().filter(|t| {
                        t.zone == TargetZone::Content
                            && t.visible_rect.is_positive()
                            && t.rect.bottom() >= c_rect.top()
                            && t.rect.top() <= c_rect.bottom()
                    });
                    let c = cur.rect.center();
                    if let Some(vis) = visible.min_by(|a, b| {
                        a.rect
                            .center()
                            .distance_sq(c)
                            .total_cmp(&b.rect.center().distance_sq(c))
                    }) {
                        set_focus(ctx, state, vis, now_secs, false, None);
                        sync_ctx_flags(ctx, state, now_secs);
                        return;
                    }
                }
                set_focus(ctx, state, cur, now_secs, false, None);
                state.controller_nav.focus_can_enter_sections = !modal_open
                    && state.selected_clip_id.is_none()
                    && state.active_tab == NavTab::Settings
                    && cur.zone == TargetZone::Content
                    && !cur.is_slider
                    && !targets.iter().any(|t| {
                        t.zone == TargetZone::Content
                            && t.id != cur.id
                            && same_row(t.rect, cur.rect)
                            && t.rect.left() < cur.rect.left()
                    });
            }

            if !modal_open && state.selected_clip_id.is_none() {
                if let Some(card) = focused_card(state) {
                    if (rising & ControllerState::WEST) != 0 {
                        if let Some(cur) = &cur_target {
                            open_clip_options_at_card(ctx, state, card.clip_id, cur.rect);
                        }
                        sync_ctx_flags(ctx, state, now_secs);
                        return;
                    }
                    if (rising & ControllerState::NORTH) != 0 {
                        state.dispatch_ipc(IpcRequest::ToggleFavorite { id: card.clip_id }, now_secs);
                        sync_ctx_flags(ctx, state, now_secs);
                        return;
                    }
                    if (rising & ControllerState::BACK) != 0 {
                        state.bulk_delete_confirm = false;
                        if let Some(pos) = state.selected_clips.iter().position(|&id| id == card.clip_id) {
                            state.selected_clips.remove(pos);
                        } else {
                            state.selected_clips.push(card.clip_id);
                        }
                        sync_ctx_flags(ctx, state, now_secs);
                        return;
                    }
                    if lt_rising || rt_rising {
                        let cols = state.controller_nav.grid_cols.max(1);
                        let jump = cols * 3;
                        let total = state.filtered_clips_arc().len();
                        if total > 0 {
                            let next_idx = if rt_rising {
                                (card.idx + jump).min(total - 1)
                            } else {
                                card.idx.saturating_sub(jump)
                            };
                            state.controller_nav.focused_clip_idx = next_idx;
                            state.controller_nav.scroll_to_focused = true;
                            if let Some(slot) = state.controller_nav.cards.iter().find(|s| s.idx == next_idx) {
                                state.controller_nav.focused_id = Some(slot.id);
                            }
                        }
                        sync_ctx_flags(ctx, state, now_secs);
                        return;
                    }
                    if (rising & ControllerState::SOUTH) != 0 && !state.selected_clips.is_empty() {
                        state.bulk_delete_confirm = false;
                        if let Some(pos) = state.selected_clips.iter().position(|&id| id == card.clip_id) {
                            state.selected_clips.remove(pos);
                        } else {
                            state.selected_clips.push(card.clip_id);
                        }
                        sync_ctx_flags(ctx, state, now_secs);
                        return;
                    }
                }
            }

            if dir_fire != (0, 0) {
                if let Some(cur) = &cur_target {
                    if cur.is_slider && dir_fire.0 != 0 {
                        let key = if raw_dx > 0 { Key::ArrowRight } else { Key::ArrowLeft };
                        push_key(ctx, state, key, true);
                    } else if !modal_open && state.selected_clip_id.is_none() && focused_card(state).is_some() {
                        let card = focused_card(state).unwrap();
                        let cols = state.controller_nav.grid_cols.max(1);
                        let total = state.filtered_clips_arc().len();
                        let mut moved_in_grid = false;
                        if total > 0 {
                            let col = card.idx % cols;
                            let next_idx = if dir_fire.0 < 0 && col > 0 {
                                Some(card.idx - 1)
                            } else if dir_fire.0 > 0 && col + 1 < cols && card.idx + 1 < total {
                                Some(card.idx + 1)
                            } else if dir_fire.1 < 0 && card.idx >= cols {
                                Some(card.idx - cols)
                            } else if dir_fire.1 > 0 && card.idx + cols < total {
                                Some(card.idx + cols)
                            } else {
                                None
                            };
                            if let Some(ni) = next_idx {
                                state.controller_nav.focused_clip_idx = ni;
                                state.controller_nav.scroll_to_focused = true;
                                if let Some(slot) = state.controller_nav.cards.iter().find(|s| s.idx == ni) {
                                    if let Some(t) = targets.iter().find(|t| t.id == slot.id) {
                                        set_focus(ctx, state, t, now_secs, false, None);
                                    } else {
                                        state.controller_nav.focused_id = Some(slot.id);
                                    }
                                }
                                moved_in_grid = true;
                            }
                        }
                        if !moved_in_grid {
                            if let Some((next, edge)) = pick_row_target(ctx, state, &targets, cur, dir_fire.0, dir_fire.1, modal_open) {
                                set_focus(ctx, state, next, now_secs, false, edge);
                            }
                        }
                    } else if let Some((next, edge)) = pick_row_target(ctx, state, &targets, cur, dir_fire.0, dir_fire.1, modal_open) {
                        if next.zone == TargetZone::SettingsSidebar {
                            if let Some(cat) = next.settings_cat {
                                if state.settings_category != cat {
                                    state.settings_category = cat;
                                    state.settings_search.clear();
                                    clear_settings_scroll(ctx, state, cat);
                                }
                            }
                        }
                        set_focus(ctx, state, next, now_secs, false, edge);
                    }
                }
            }

            if (rising & ControllerState::SOUTH) != 0 {
                if let Some(cur) = &cur_target {
                    if cur.zone == TargetZone::SettingsSidebar && cur.settings_cat.is_some() {
                        let c_rect = content_rect(ctx, state);
                        if let Some(first) = first_content_target(&targets, c_rect, false) {
                            set_focus(ctx, state, first, now_secs, false, Some(-1));
                        }
                    } else if cur.is_text {
                        state.controller_nav.editing_text = true;
                        ctx.memory_mut(|m| m.request_focus(cur.id));
                    } else {
                        ctx.memory_mut(|m| m.request_focus(cur.id));
                        state.controller_nav.holding_enter = true;
                        push_key(ctx, state, Key::Enter, true);
                    }
                }
            }

            if (rising & ControllerState::EAST) != 0 {
                handle_b_back(ctx, state);
            }
        }
    }

    sync_ctx_flags(ctx, state, now_secs);
}

fn handle_b_back(ctx: &egui::Context, state: &mut RewindUiState) {
    if state.clip_context_menu.is_some() {
        state.clip_context_menu = None;
        v1::close_clip_menu(ctx);
        return;
    }
    if state.active_popup != ActivePopup::None {
        state.active_popup = ActivePopup::None;
        return;
    }
    if v1::popup_was_open(ctx) {
        push_key(ctx, state, Key::Escape, true);
        return;
    }
    if !state.snapshot.config.onboarding_completed || state.force_onboarding_preview {
        return;
    }
    if !state.store_build && matches!(&state.update_status, UpdateStatus::Downloading(_)) {
        return;
    }
    if state.rename_modal_clip.is_some() {
        state.rename_modal_clip = None;
        return;
    }
    if state.cloud_delete.take().is_some() {
        return;
    }
    if state.edit_discard_prompt_open {
        state.edit_discard_prompt_open = false;
        return;
    }
    if state.trim_replace_confirm.is_some() {
        state.trim_replace_confirm = None;
        return;
    }
    if state.show_import_modal {
        state.show_import_modal = false;
        return;
    }
    if state.show_close_recording_notice {
        state.show_close_recording_notice = false;
        return;
    }
    if state.tour_step.is_some() {
        state.tour_step = None;
        return;
    }
    if state.controller_nav.player_controls_focus {
        state.controller_nav.player_controls_focus = false;
        return;
    }
    if state.selected_clip_id.is_some() {
        if state.modal_fullscreen {
            state.modal_fullscreen = false;
        } else if state.modal_editor_open {
            if state.snapshot.config.ui_theme == UiTheme::Medal {
                if state.has_unsaved_clip_edits() {
                    state.edit_discard_prompt_open = true;
                } else {
                    state.modal_editor_open = false;
                }
            } else {
                v1::leave_clip(ctx, state, v1::Leave::Player);
            }
        } else if state.snapshot.config.ui_theme == UiTheme::Medal {
            if state.has_unsaved_clip_edits() {
                state.edit_discard_prompt_open = true;
            } else {
                state.close_clip_modal();
            }
        } else {
            v1::leave_clip(ctx, state, v1::Leave::Close(None));
        }
        return;
    }
    if !state.selected_clips.is_empty() {
        state.clear_clip_selection();
        return;
    }
    if state.active_tab != NavTab::Home {
        state.navigate(NavTab::Home);
        reset_focus(ctx, state, 1);
    }
}

fn sync_ctx_flags(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    let active = state.controller_nav.active;
    let fullscreen_hide = if let Some(cid) = state.selected_clip_id.filter(|_| state.modal_fullscreen)
    {
        let last = ctx
            .data(|d| d.get_temp::<f64>(Id::new(("player_hud_active", cid))))
            .unwrap_or(state.modal_opened_at);
        (now_secs - last) >= FULLSCREEN_HIDE_SECS && !state.controller_nav.player_controls_focus
    } else {
        false
    };
    let show_strip = active && !fullscreen_hide;
    let slide = ctx.animate_bool_with_time(Id::new("pad_strip_slide"), show_strip, STRIP_SLIDE_SECS);
    state.controller_nav.strip_height = STRIP_H * slide;
    let modal_open = is_modal_or_popup_open(ctx, state);
    let scroll_delta = std::mem::take(&mut state.controller_nav.pending_scroll_delta);
    let scroll_rect = state.controller_nav.pending_scroll_rect.take();
    let scroll_edge = state.controller_nav.pending_scroll_edge.take();
    ctx.data_mut(|d| {
        d.insert_temp(Id::new("pad_active"), active);
        d.insert_temp(Id::new("pad_focused_id"), state.controller_nav.focused_id);
        d.insert_temp(Id::new("pad_focus_since"), state.controller_nav.focus_since_secs);
        d.insert_temp(Id::new("pad_focus_rect"), state.controller_nav.focus_rect);
        d.insert_temp(Id::new("pad_modal_open"), modal_open);
        if scroll_delta.abs() > 0.01 {
            let prev = d.get_temp::<f32>(Id::new("pad_scroll_delta")).unwrap_or(0.0);
            d.insert_temp(Id::new("pad_scroll_delta"), prev + scroll_delta);
        }
        if let Some(r) = scroll_rect {
            d.insert_temp(Id::new("pad_scroll_rect"), r);
            d.insert_temp(Id::new("pad_scroll_edge"), scroll_edge);
        }
    });
    if active {
        ctx.input_mut(|i| {
            i.pointer = egui::PointerState::default();
            i.events.retain(|e| !matches!(e, egui::Event::PointerMoved(_)));
        });
        ctx.set_cursor_icon(CursorIcon::None);
    }
}

#[cfg(test)]
thread_local! {
    static TEST_PAD: std::cell::RefCell<Option<Option<(ControllerState, u16)>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub fn set_test_pad(pad: Option<Option<(ControllerState, u16)>>) {
    TEST_PAD.with(|p| *p.borrow_mut() = pad);
}

pub fn handle_input(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    let focused = ctx.input(|i| i.focused);
    #[cfg(test)]
    let polled = TEST_PAD.with(|p| {
        if let Some(val) = p.borrow_mut().as_mut() {
            let out = *val;
            if let Some((_, ref mut rising)) = val {
                *rising = 0;
            }
            Some(out)
        } else {
            None
        }
    });
    #[cfg(test)]
    let polled = match polled {
        Some(v) => v,
        None => rewind::overlay::controller::poll_active_controller_with_rising(),
    };
    #[cfg(not(test))]
    let polled = rewind::overlay::controller::poll_active_controller_with_rising();
    process_frame(ctx, state, focused, polled, now_secs);
}

pub fn actions(ctx: &egui::Context, state: &RewindUiState) -> Vec<PadAction> {
    let t = |s: &'static str| tr_ui(s).to_owned();
    let mut list = Vec::new();
    let modal_open = is_modal_or_popup_open(ctx, state);

    if state.rebind_target != RebindTarget::None {
        list.push(PadAction { glyph: PadGlyph::East, label: t("Cancel"), hold: false });
        return list;
    }
    if state.controller_nav.editing_text {
        list.push(PadAction { glyph: PadGlyph::East, label: t("Done"), hold: false });
        return list;
    }
    if modal_open {
        let hold = state.bulk_delete_confirm;
        list.push(PadAction {
            glyph: PadGlyph::South,
            label: if hold { t("Hold") } else { t("Select") },
            hold,
        });
        if state.snapshot.config.onboarding_completed && !state.force_onboarding_preview {
            list.push(PadAction { glyph: PadGlyph::East, label: t("Back"), hold: false });
        }
        list.push(PadAction { glyph: PadGlyph::DpadAll, label: t("Move"), hold: false });
        return list;
    }

    if let Some(clip_id) = state.selected_clip_id {
        if state.controller_nav.player_controls_focus {
            list.push(PadAction { glyph: PadGlyph::South, label: t("Select"), hold: false });
            list.push(PadAction { glyph: PadGlyph::East, label: t("Video"), hold: false });
            list.push(PadAction { glyph: PadGlyph::DpadAll, label: t("Move"), hold: false });
            return list;
        }
        let clip = state.snapshot.clips.iter().find(|c| c.id == clip_id);
        let play_lbl = if state.player_playing { t("Pause") } else { t("Play") };
        list.push(PadAction { glyph: PadGlyph::South, label: play_lbl, hold: false });
        list.push(PadAction { glyph: PadGlyph::East, label: t("Back"), hold: false });
        if state.modal_editor_open {
            list.push(PadAction { glyph: PadGlyph::West, label: t("Split"), hold: false });
            let part_lbl = if state.edit_selected_vid_seg.is_some() {
                t("Delete part")
            } else {
                t("Select part")
            };
            list.push(PadAction { glyph: PadGlyph::North, label: part_lbl, hold: false });
            list.push(PadAction { glyph: PadGlyph::LbRb, label: t("1s"), hold: false });
            list.push(PadAction { glyph: PadGlyph::LtRt, label: t("Trim"), hold: false });
            list.push(PadAction { glyph: PadGlyph::DpadLR, label: t("Frame"), hold: false });
            list.push(PadAction { glyph: PadGlyph::RightStickLR, label: t("Scrub"), hold: false });
            list.push(PadAction { glyph: PadGlyph::Menu, label: t("Save"), hold: false });
        } else {
            if state.snapshot.config.clip_editor_enabled {
                list.push(PadAction { glyph: PadGlyph::West, label: t("Edit"), hold: false });
            }
            let fav_lbl = if clip.is_some_and(|c| c.favorite) {
                t("Unfavorite")
            } else {
                t("Favorite")
            };
            list.push(PadAction { glyph: PadGlyph::North, label: fav_lbl, hold: false });
            list.push(PadAction { glyph: PadGlyph::LbRb, label: t("Clip"), hold: false });
            if clip.is_some_and(|c| !c.markers.is_empty()) {
                list.push(PadAction { glyph: PadGlyph::LtRt, label: t("Marker"), hold: false });
            }
            list.push(PadAction { glyph: PadGlyph::DpadLR, label: t("Seek"), hold: false });
            list.push(PadAction { glyph: PadGlyph::RightStickLR, label: t("Scrub"), hold: false });
            list.push(PadAction { glyph: PadGlyph::RightStickPress, label: t("Fullscreen"), hold: false });
            list.push(PadAction { glyph: PadGlyph::View, label: t("Bookmark"), hold: false });
            list.push(PadAction { glyph: PadGlyph::Menu, label: t("Export"), hold: false });
        }
        return list;
    }

    if let Some(card) = focused_card(state) {
        let clip = state.snapshot.clips.iter().find(|c| c.id == card.clip_id);
        let a_lbl = if !state.selected_clips.is_empty() {
            if state.selected_clips.contains(&card.clip_id) {
                t("Unselect")
            } else {
                t("Select")
            }
        } else {
            t("Play")
        };
        list.push(PadAction { glyph: PadGlyph::South, label: a_lbl, hold: false });
        if state.active_tab != NavTab::Home || !state.selected_clips.is_empty() {
            list.push(PadAction { glyph: PadGlyph::East, label: t("Back"), hold: false });
        }
        list.push(PadAction { glyph: PadGlyph::West, label: t("Options"), hold: false });
        let fav_lbl = if clip.is_some_and(|c| c.favorite) {
            t("Unfavorite")
        } else {
            t("Favorite")
        };
        list.push(PadAction { glyph: PadGlyph::North, label: fav_lbl, hold: false });
        list.push(PadAction { glyph: PadGlyph::LbRb, label: t("Tab"), hold: false });
        list.push(PadAction { glyph: PadGlyph::LtRt, label: t("Page"), hold: false });
        list.push(PadAction { glyph: PadGlyph::DpadAll, label: t("Move"), hold: false });
        list.push(PadAction { glyph: PadGlyph::View, label: t("Select"), hold: false });
        list.push(PadAction { glyph: PadGlyph::Menu, label: t("Settings"), hold: false });
        return list;
    }

    let a_label = if state.active_tab == NavTab::Settings && state.controller_nav.focus_in_settings_list {
        t("Open")
    } else {
        t("Select")
    };
    list.push(PadAction { glyph: PadGlyph::South, label: a_label, hold: false });
    if state.active_tab != NavTab::Home {
        list.push(PadAction { glyph: PadGlyph::East, label: t("Back"), hold: false });
    }
    list.push(PadAction { glyph: PadGlyph::LbRb, label: t("Tab"), hold: false });
    if state.active_tab == NavTab::Settings {
        list.push(PadAction { glyph: PadGlyph::LtRt, label: t("Section"), hold: false });
        if state.controller_nav.focus_can_enter_sections {
            list.push(PadAction { glyph: PadGlyph::DpadLeft, label: t("Sections"), hold: false });
        }
    }
    list.push(PadAction { glyph: PadGlyph::DpadAll, label: t("Move"), hold: false });
    list.push(PadAction { glyph: PadGlyph::RightStickUD, label: t("Scroll"), hold: false });
    list.push(PadAction {
        glyph: PadGlyph::Menu,
        label: if state.active_tab == NavTab::Settings { t("Home") } else { t("Settings") },
        hold: false,
    });
    list
}

pub fn paint_focus_ring(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    if !state.controller_nav.active || any_flyout_open(ctx) {
        return;
    }
    if state.selected_clip_id.is_some()
        && !state.controller_nav.player_controls_focus
        && !is_modal_or_popup_open(ctx, state)
    {
        return;
    }
    let Some(mut target_rect) = state.controller_nav.focus_rect else {
        return;
    };
    let mut is_top_bar_target = false;
    if let Some(fid) = state.controller_nav.focused_id {
        if let Some((live_rect, lid)) = ctx.viewport(|v| {
            v.this_pass
                .widgets
                .get(fid)
                .map(|w| (w.rect, w.layer_id))
        }) {
            if live_rect.is_finite() && live_rect.width() >= 8.0 && live_rect.height() >= 8.0 {
                let delta = live_rect.min - target_rect.min;
                if delta.length_sq() > 0.01 {
                    if let Some(ref mut from) = state.controller_nav.focus_ring_from {
                        *from = from.translate(delta);
                    }
                }
                target_rect = live_rect;
                state.controller_nav.focus_rect = Some(live_rect);
                is_top_bar_target = chrome(ctx, fid) || lid.id == Id::new("v1_top_bar")
                    || lid.id == Id::new("v2_top_bar")
                    || lid.id == Id::new("top_command_bar");
            }
        }
    }
    let reduced = v1::reduced_motion();
    let draw_rect = if reduced {
        target_rect
    } else if let Some(from) = state.controller_nav.focus_ring_from {
        let p = ((now_secs - state.controller_nav.focus_ring_at) / RING_GLIDE_SECS).clamp(0.0, 1.0) as f32;
        let e = 1.0 - (1.0 - p).powi(3);
        if p < 1.0 {
            ctx.request_repaint();
        }
        Rect::from_min_max(from.min.lerp(target_rect.min, e), from.max.lerp(target_rect.max, e))
    } else {
        target_rect
    };
    state.controller_nav.focus_ring_rect = Some(draw_rect);

    let fade = if reduced || state.controller_nav.focus_ring_fade_at <= 0.0 {
        1.0
    } else {
        let p = ((now_secs - state.controller_nav.focus_ring_fade_at) / RING_GLIDE_SECS).clamp(0.0, 1.0) as f32;
        if p < 1.0 {
            ctx.request_repaint();
        } else {
            state.controller_nav.focus_ring_fade_at = 0.0;
        }
        1.0 - (1.0 - p).powi(3)
    };

    let ring_color = if state.snapshot.config.ui_theme == UiTheme::Medal {
        MEDAL_PRIMARY
    } else {
        v1::ink()
    }
    .gamma_multiply(fade);
    let modal_open = is_modal_or_popup_open(ctx, state);
    let base_painter = ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("pad_focus_ring_layer")));
    let painter = if !modal_open && state.selected_clip_id.is_none() && !is_top_bar_target {
        let screen = ctx.screen_rect();
        let clip = Rect::from_min_max(
            Pos2::new(screen.left(), top_bar_bottom(ctx, state)),
            Pos2::new(screen.right(), screen.bottom() - reserved_bottom(state)),
        );
        base_painter.with_clip_rect(clip)
    } else {
        base_painter
    };
    let expanded = draw_rect.expand(2.5);
    let round = Rounding::same((expanded.height() * 0.5).min(12.0));
    painter.rect_stroke(
        expanded.expand(1.5),
        round,
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0, 0, 0, (210.0 * fade) as u8)),
    );
    painter.rect_stroke(expanded, round, Stroke::new(2.5_f32, ring_color));
}

#[derive(Clone, Copy)]
pub(super) struct Shortcut {
    pub combo: rewind::controller_hotkeys::Combo,
    ps: bool,
    ps4: bool,
}

impl Shortcut {
    pub fn label(self) -> String {
        if self.combo.mask() == 0 {
            tr_ui("None").to_owned()
        } else {
            self.combo.label(self.ps, self.ps4)
        }
    }
    pub fn width(self) -> f32 {
        self.combo
            .0
            .iter()
            .filter(|b| **b != 0)
            .map(|b| match b.trailing_zeros() {
                12 if self.ps => 46.0,
                13 if self.ps => 42.0,
                _ => 22.0,
            })
            .sum::<f32>()
            + self.combo.mask().count_ones().saturating_sub(1) as f32 * 10.0
    }
    pub fn paint(self, ui: &Ui, center: Pos2) {
        let mut x = center.x - self.width() * 0.5;
        let p = ui.painter();
        for (i, key) in self.combo.0.into_iter().filter(|b| *b != 0).enumerate() {
            if i > 0 {
                p.text(
                    Pos2::new(x + 5.0, center.y),
                    egui::Align2::CENTER_CENTER,
                    "+",
                    FontId::proportional(11.0),
                    Color32::WHITE,
                );
                x += 10.0;
            }
            let glyph = match key.trailing_zeros() {
                0 => PadGlyph::South,
                1 => PadGlyph::East,
                2 => PadGlyph::West,
                3 => PadGlyph::North,
                12 => PadGlyph::Menu,
                13 => PadGlyph::View,
                n => PadGlyph::Single(n as usize),
            };
            x += paint_glyph(
                p,
                Rect::from_center_size(Pos2::new(x + 11.0, center.y), Vec2::splat(22.0)),
                glyph,
                self.ps,
                self.ps4,
            );
        }
    }
}

pub(super) fn publish_hotkeys(ctx: &egui::Context, state: &RewindUiState) {
    let nav = &state.controller_nav;
    let cfg = &state.snapshot.config;
    let (ps, ps4) = rewind::controller_hotkeys::style(
        cfg.keystrokes.controller_labels,
        nav.kind == ControllerKind::PlayStation,
        nav.is_ps4,
    );
    let keys = cfg.controller_hotkeys;
    let mut held = rewind::controller_hotkeys::Combo::default();
    for (dst, src) in held.0.iter_mut().zip(&nav.binding.chord) {
        *dst = *src;
    }
    if nav.active && state.rebind_target != RebindTarget::None {
        let message = if !nav.binding.error.is_empty() {
            nav.binding.error.clone()
        } else {
            format!(
                "{} · {}",
                tr_ui(if state.rebind_target == RebindTarget::PushToTalk {
                    "Press one or more buttons"
                } else {
                    "Press 2 or 3 buttons together"
                }),
                tr_ui("B cancels, Y for no hotkey")
            )
        };
        ctx.data_mut(|d| d.insert_temp(Id::new("pad_bind_message"), message));
    }
    ctx.data_mut(|d| {
        d.insert_temp(Id::new("pad_shortcuts"), (keys, ps, ps4, held));
    });
}

pub(super) fn shortcut(ctx: &egui::Context, title: &str, waiting: bool) -> Option<Shortcut> {
    use rewind::controller_hotkeys::{Bindings, Combo, ACTIONS};
    if !is_active(ctx) {
        return None;
    }
    let (keys, ps, ps4, held) =
        ctx.data(|d| d.get_temp::<(Bindings, bool, bool, Combo)>(Id::new("pad_shortcuts")))?;
    let target = if title == "Snipping Hotkey" {
        RebindTarget::Snip
    } else {
        ACTIONS.into_iter().find(|a| a.title() == title)?
    };
    Some(Shortcut {
        combo: if waiting { held } else { keys.get(target) },
        ps,
        ps4,
    })
}

pub(super) fn hint(ui: &Ui, title: &str) -> Option<Shortcut> {
    shortcut(ui.ctx(), title, false).filter(|s| s.combo.mask() != 0)
}

pub(super) fn hint_label(ui: &Ui, keyboard: &str) -> String {
    hint(ui, "Save Clip")
        .map(|s| s.label())
        .unwrap_or_else(|| rewind::win_ffi::hotkey_display_label(keyboard))
}

pub(super) fn bind_message(ui: &Ui) -> String {
    ui.data(|d| d.get_temp::<String>(Id::new("pad_bind_message")))
        .unwrap_or_default()
}

fn paint_glyph(p: &egui::Painter, rect: Rect, glyph: PadGlyph, ps: bool, is_ps4: bool) -> f32 {
    let c = rect.center();
    let h = 22.0_f32;
    let r = h * 0.5;
    let dark = Color32::from_rgb(24, 24, 28);
    let border = Color32::from_rgba_unmultiplied(255, 255, 255, 45);
    let fg = Color32::WHITE;
    let font = FontId::proportional(11.5);

    match glyph {
        PadGlyph::Single(n) => {
            if (8..=11).contains(&n) {
                let v=[-Vec2::Y,Vec2::Y,-Vec2::X,Vec2::X][n-8];
                for axis in [Vec2::X,Vec2::Y] {
                    p.line_segment([c-axis*7.0,c+axis*7.0],Stroke::new(6.0_f32,border));
                }
                p.line_segment([c,c+v*8.0],Stroke::new(5.0_f32,fg));
            } else {
                let label=match (ps,n){(true,4)=>"L1",(true,5)=>"R1",(true,14)=>"L2",(true,15)=>"R2",_=>rewind::controller_hotkeys::BUTTONS[n]};
                let radius=if n==6 || n==7{11.0}else{5.0};
                p.rect(rect,Rounding::same(radius),dark,Stroke::new(1.0_f32,border));
                p.text(c,egui::Align2::CENTER_CENTER,label,FontId::proportional(10.0),fg);
            }
            h
        }
        PadGlyph::South | PadGlyph::East | PadGlyph::West | PadGlyph::North => {
            let center = Pos2::new(rect.left() + r, c.y);
            p.circle_filled(center, r, dark);
            p.circle_stroke(center, r, Stroke::new(1.0_f32, border));
            if ps {
                match glyph {
                    PadGlyph::South => {
                        let col = Color32::from_rgb(90, 162, 255);
                        let d = 4.5_f32;
                        p.line_segment([center + Vec2::new(-d, -d), center + Vec2::new(d, d)], Stroke::new(2.0_f32, col));
                        p.line_segment([center + Vec2::new(d, -d), center + Vec2::new(-d, d)], Stroke::new(2.0_f32, col));
                    }
                    PadGlyph::East => {
                        let col = Color32::from_rgb(255, 102, 102);
                        p.circle_stroke(center, 5.0, Stroke::new(2.0_f32, col));
                    }
                    PadGlyph::West => {
                        let col = Color32::from_rgb(232, 121, 249);
                        let sq = Rect::from_center_size(center, Vec2::splat(9.0));
                        p.rect_stroke(sq, Rounding::same(1.0), Stroke::new(2.0_f32, col));
                    }
                    PadGlyph::North => {
                        let col = Color32::from_rgb(74, 222, 128);
                        let pts = vec![
                            center + Vec2::new(0.0, -5.0),
                            center + Vec2::new(5.0, 4.0),
                            center + Vec2::new(-5.0, 4.0),
                        ];
                        p.add(Shape::closed_line(pts, Stroke::new(2.0_f32, col)));
                    }
                    _ => {}
                }
            } else {
                let (ch, col) = match glyph {
                    PadGlyph::South => ("A", Color32::from_rgb(74, 222, 128)),
                    PadGlyph::East => ("B", Color32::from_rgb(248, 113, 113)),
                    PadGlyph::West => ("X", Color32::from_rgb(96, 165, 250)),
                    _ => ("Y", Color32::from_rgb(250, 204, 21)),
                };
                p.text(center, egui::Align2::CENTER_CENTER, ch, font, col);
            }
            h
        }
        PadGlyph::LbRb => {
            let txt = if ps { "L1/R1" } else { "LB/RB" };
            let w = 42.0_f32;
            let pill = Rect::from_min_size(Pos2::new(rect.left(), c.y - 8.5), Vec2::new(w, 17.0));
            p.rect_filled(pill, Rounding::same(6.0), dark);
            p.rect_stroke(pill, Rounding::same(6.0), Stroke::new(1.0_f32, border));
            p.text(pill.center(), egui::Align2::CENTER_CENTER, txt, FontId::proportional(10.5), fg);
            w
        }
        PadGlyph::LtRt => {
            let txt = if ps { "L2/R2" } else { "LT/RT" };
            let w = 42.0_f32;
            let pill = Rect::from_min_size(Pos2::new(rect.left(), c.y - r), Vec2::new(w, h));
            p.rect_filled(pill, Rounding::same(5.0), dark);
            p.rect_stroke(pill, Rounding::same(5.0), Stroke::new(1.0_f32, border));
            p.text(pill.center(), egui::Align2::CENTER_CENTER, txt, FontId::proportional(10.5), fg);
            w
        }
        PadGlyph::DpadAll | PadGlyph::DpadLR | PadGlyph::DpadLeft => {
            let center = Pos2::new(rect.left() + r, c.y);
            let dim = Color32::from_rgba_unmultiplied(255, 255, 255, 65);
            let arm = 3.5_f32;
            let len = 8.5_f32;
            let v_col = if glyph == PadGlyph::DpadAll { fg } else { dim };
            let h_col = if glyph == PadGlyph::DpadLeft { dim } else { fg };
            p.rect_filled(Rect::from_center_size(center, Vec2::new(arm * 2.0, len * 2.0)), Rounding::same(2.0), v_col);
            p.rect_filled(Rect::from_center_size(center, Vec2::new(len * 2.0, arm * 2.0)), Rounding::same(2.0), h_col);
            if glyph == PadGlyph::DpadLeft {
                p.rect_filled(Rect::from_center_size(center - Vec2::new(len * 0.5, 0.0), Vec2::new(len, arm * 2.0)), Rounding::same(2.0), fg);
            }
            h
        }
        PadGlyph::RightStickUD | PadGlyph::RightStickLR | PadGlyph::RightStickPress => {
            let center = Pos2::new(rect.left() + r, c.y);
            p.circle_filled(center, r, dark);
            p.circle_stroke(center, r, Stroke::new(1.5_f32, fg));
            let label = if glyph == PadGlyph::RightStickPress { "R3" } else { "R" };
            p.text(center, egui::Align2::CENTER_CENTER, label, FontId::proportional(10.0), fg);
            h
        }
        PadGlyph::View => {
            let w = if ps { 42.0 } else { 22.0 };
            let box_r = Rect::from_min_size(Pos2::new(rect.left(), c.y - 9.0), Vec2::new(w, 18.0));
            p.rect_filled(box_r, Rounding::same(6.0), dark);
            p.rect_stroke(box_r, Rounding::same(6.0), Stroke::new(1.0_f32, border));
            if ps {
                let txt = if is_ps4 { "Share" } else { "Create" };
                p.text(box_r.center(), egui::Align2::CENTER_CENTER, txt, FontId::proportional(9.5), fg);
            } else {
                let a = Rect::from_center_size(box_r.center() + Vec2::new(-2.0, -1.5), Vec2::splat(6.5));
                let b = Rect::from_center_size(box_r.center() + Vec2::new(2.0, 1.5), Vec2::splat(6.5));
                p.rect_stroke(a, Rounding::same(1.0), Stroke::new(1.2_f32, fg));
                p.rect_stroke(b, Rounding::same(1.0), Stroke::new(1.2_f32, fg));
            }
            w
        }
        PadGlyph::Menu => {
            let w = if ps { 46.0 } else { 22.0 };
            let box_r = Rect::from_min_size(Pos2::new(rect.left(), c.y - 9.0), Vec2::new(w, 18.0));
            p.rect_filled(box_r, Rounding::same(6.0), dark);
            p.rect_stroke(box_r, Rounding::same(6.0), Stroke::new(1.0_f32, border));
            if ps {
                p.text(box_r.center(), egui::Align2::CENTER_CENTER, "Options", FontId::proportional(9.5), fg);
            } else {
                for dy in [-3.5_f32, 0.0, 3.5] {
                    p.line_segment(
                        [box_r.center() + Vec2::new(-4.5, dy), box_r.center() + Vec2::new(4.5, dy)],
                        Stroke::new(1.5_f32, fg),
                    );
                }
            }
            w
        }
    }
}

pub fn render_hint_strip(ctx: &egui::Context, state: &RewindUiState) {
    let h = state.controller_nav.strip_height;
    if h <= 0.5 {
        return;
    }
    let screen = ctx.screen_rect();
    let strip_rect = Rect::from_min_max(
        Pos2::new(screen.left(), screen.bottom() - h),
        screen.max,
    );
    let (ps,is_ps4)=rewind::controller_hotkeys::style(state.snapshot.config.keystrokes.controller_labels,state.controller_nav.kind==ControllerKind::PlayStation,state.controller_nav.is_ps4);
    let acts = actions(ctx, state);

    let (bg, line_col, text_col) = if state.snapshot.config.ui_theme == UiTheme::Medal {
        (MEDAL_BAR_BG, Color32::from_rgb(0x2A, 0x2A, 0x2D), MEDAL_PRIMARY)
    } else {
        (v1::surface_1(), v1::hairline(), v1::ink())
    };

    egui::Area::new(Id::new("pad_hint_strip"))
        .order(Order::Foreground)
        .fixed_pos(strip_rect.left_top())
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(strip_rect.size(), Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, Rounding::ZERO, bg);
            p.line_segment([rect.left_top(), rect.right_top()], Stroke::new(1.0_f32, line_col));

            let font = FontId::proportional(12.5);
            let mut left_used = 16.0_f32;
            if !state.controller_nav.focus_label.is_empty() {
                let g = p.layout_no_wrap(state.controller_nav.focus_label.clone(), font.clone(), text_col);
                let w = g.size().x;
                p.galley(Pos2::new(rect.left() + 16.0, rect.center().y - g.size().y * 0.5), g, text_col);
                left_used += w + 16.0;
            }

            let max_right_w = (rect.width() - left_used - 16.0).max(160.0);
            let mut measured: Vec<(&PadAction, f32, f32)> = Vec::new();
            let mut total_w = 0.0_f32;
            for act in &acts {
                let icon_w = match act.glyph {
                    PadGlyph::LbRb | PadGlyph::LtRt => 42.0,
                    PadGlyph::View if ps => 42.0,
                    PadGlyph::Menu if ps => 46.0,
                    _ => 22.0,
                };
                let label_w = p.layout_no_wrap(act.label.clone(), font.clone(), text_col).size().x;
                let item_w = icon_w + 6.0 + label_w;
                let gap = if measured.is_empty() { 0.0 } else { 14.0 };
                if total_w + gap + item_w > max_right_w && measured.len() >= 2 {
                    break;
                }
                total_w += gap + item_w;
                measured.push((act, icon_w, label_w));
            }

            let mut x = rect.right() - 16.0 - total_w;
            for (idx, (act, icon_w, label_w)) in measured.into_iter().enumerate() {
                if idx > 0 {
                    x += 14.0;
                }
                let g_rect = Rect::from_min_size(Pos2::new(x, rect.center().y - 11.0), Vec2::new(icon_w, 22.0));
                let drawn_w = paint_glyph(p, g_rect, act.glyph, ps, is_ps4);
                p.text(
                    Pos2::new(x + drawn_w + 6.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    &act.label,
                    font.clone(),
                    text_col,
                );
                x += drawn_w + 6.0 + label_w;
            }
        });
}
