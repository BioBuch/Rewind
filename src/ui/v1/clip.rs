use super::*;
use rewind::player::AudioTrackInfo;

const PANEL_W: f32 = 280.0;
const SPEED_H: f32 = 72.0;
const HEADER_H: f32 = 56.0;
const NAME_SIZE: f32 = 24.0;
const NAME_PAD: f32 = 12.0;
const NAME_LIFT: f32 = 2.0;
const CONTROLS_H: f32 = 58.0;
const CONTROLS_REST_SECS: f64 = 2.0;
const NAMES_W: f32 = 200.0;
const HANDLE_W: f32 = 12.0;
const NEXT_H: std::ops::RangeInclusive<f32> = 72.0..=160.0;
const NEXT_NAMES_W: f32 = 150.0;
const NEXT_GAP: f32 = 10.0;

fn video_round() -> f32 {
    pick(20.0, 14.0)
}

fn board() -> Color32 {
    pick(glass(surface_1()), canvas())
}

fn page_rect(ctx: &egui::Context) -> Rect {
    let bottom = ctx.data(|d| d.get_temp::<f32>(Id::new("pad_reserved_bottom")).unwrap_or(0.0));
    if refresh() {
        shell::panel_rect(ctx)
    } else {
        let screen = ctx.screen_rect();
        Rect::from_min_max(
            screen.left_top() + Vec2::new(0.0, TOP_BAR_H),
            Pos2::new(screen.max.x, (screen.max.y - bottom).max(TOP_BAR_H + 100.0)),
        )
    }
}

#[derive(Clone)]
pub enum Leave {
    Player,
    Close(Option<NavTab>),
    Clip(i64),
}

pub struct Page<'a> {
    pub clip: &'a ClipRecord,
    pub prev: Option<i64>,
    pub next: Option<i64>,
    pub loading: bool,
    pub audio_loading: bool,
    pub thumb: Option<&'a TextureHandle>,
    pub tracks: &'a [AudioTrackInfo],
}

impl Page<'_> {
    fn dur(&self) -> f32 {
        self.clip.duration_secs.max(0.5)
    }
}

fn edited(state: &RewindUiState, dur: f32) -> bool {
    state.trim_start_secs > 0.05
        || (dur - state.trim_end_secs) > 0.05
        || !state.edit_muted_tracks.is_empty()
        || !state.edit_track_volumes.is_empty()
        || state.edit_solo_track.is_some()
        || !state.edit_cut_ranges.is_empty()
        || !state.edit_audio_mute_ranges.is_empty()
        || state.selected_clip_id.is_some_and(|id| state.saved_speed(id) != 1.0)
}

fn has_splits(state: &RewindUiState) -> bool {
    !state.edit_split_points.is_empty() || !state.edit_audio_split_points.is_empty()
}

fn open_clip_secs(state: &RewindUiState) -> f32 {
    state
        .snapshot
        .clips
        .iter()
        .find(|c| Some(c.id) == state.selected_clip_id)
        .map_or(0.5, |c| c.duration_secs.max(0.5))
}

pub fn leave(ctx: &egui::Context, state: &mut RewindUiState, to: Leave) {
    if edited(state, open_clip_secs(state)) || has_splits(state) {
        ctx.data_mut(|d| d.insert_temp(Id::new("v1_leave_to"), to));
        state.edit_discard_prompt_open = true;
    } else {
        leave_now(ctx, state, to);
    }
}

fn leave_now(ctx: &egui::Context, state: &mut RewindUiState, to: Leave) {
    match to {
        Leave::Player => {
            reset_edits(state);
            state.modal_editor_open = false;
        }
        Leave::Close(tab) => {
            state.close_clip_modal();
            if let Some(tab) = tab {
                state.navigate(tab);
            }
        }
        Leave::Clip(id) => {
            let Some(clip) = state.snapshot.clips.iter().find(|c| c.id == id).cloned() else {
                return;
            };
            let kept = (state.modal_fullscreen, state.modal_editor_open);
            state.open_clip_modal_with_ctx(ctx, &clip, ctx.input(|i| i.time));
            (state.modal_fullscreen, state.modal_editor_open) = kept;
        }
    }
}

fn open_editor(state: &mut RewindUiState) {
    state.modal_editor_open = true;
    state.rename_editing = false;
    state.player_speed = 1.0;
}

fn reset_edits(state: &mut RewindUiState) {
    state.trim_start_secs = 0.0;
    state.trim_end_secs = open_clip_secs(state);
    state.edit_split_points.clear();
    state.edit_cut_ranges.clear();
    state.edit_audio_split_points.clear();
    state.edit_audio_mute_ranges.clear();
    state.edit_muted_tracks.clear();
    state.edit_track_volumes.clear();
    state.edit_solo_track = None;
    state.player_speed = 1.0;
    state.edit_selected_vid_seg = None;
    state.edit_selected_aud_seg = None;
    send_edits(state, 0);
}

fn send_edits(state: &RewindUiState, tracks: usize) {
    if let Some(dec) = &state.decoder {
        dec.set_edit_state(
            state.effective_muted_tracks(tracks),
            state.edit_audio_mute_ranges.clone(),
            state.edit_cut_ranges.clone(),
        );
        dec.set_track_volumes(state.active_stem_gains_vec(tracks));
    }
}

fn save(state: &mut RewindUiState, page: &Page, overwrite: bool, now_secs: f64) {
    let tracks = page.tracks.len();
    let request = IpcRequest::TrimClip {
        id: page.clip.id,
        start_secs: state.trim_start_secs,
        end_secs: state.trim_end_secs,
        vertical_9_16: false,
        overwrite,
        muted_audio_tracks: state.effective_muted_tracks(tracks),
        cut_ranges: state.edit_cut_ranges.clone(),
        audio_mute_ranges: state.edit_audio_mute_ranges.clone(),
        track_volumes: state.active_stem_gains_vec(tracks),
        speed: state.saved_speed(page.clip.id),
    };
    if overwrite {
        drop(state.decoder.take());
        state.player_texture = None;
        state.invalidate_thumb_cache(&page.clip.thumb_path);
        state.trim_replace_confirm = None;
    }
    state.dispatch_ipc(request, now_secs);
    state.close_clip_modal();
}

pub fn render(ctx: &egui::Context, state: &mut RewindUiState, page: Page, now_secs: f64) {
    let screen = ctx.screen_rect();
    let body = Rect::from_min_max(
        Pos2::new(screen.left() + 40.0, screen.top() + TOP_BAR_H + 28.0),
        Pos2::new(screen.right() - 40.0, screen.bottom() - 28.0),
    );
    let shown = egui::Area::new(Id::new("v1_clip_page"))
        .order(Order::Middle)
        .constrain(false)
        .fade_in(false)
        .fixed_pos(page_rect(ctx).min)
        .show(ctx, |ui| {
            ui.set_min_size(page_rect(ctx).size());
            if refresh() {
                refreshed(ui, state, &page, page_rect(ctx), now_secs);
                return;
            }
            let left = Rect::from_min_max(body.min, Pos2::new(body.right() - PANEL_W - GAP, body.bottom()));
            header(ui, state, &page, left, now_secs);
            stage(ui, state, &page, body, left, now_secs);
        });
    motion::enter(ctx, shown.response.layer_id, None);
    if state.trim_replace_confirm == Some(page.clip.id) {
        let answer = dialog(
            ctx,
            "v1_replace",
            tr_ui("Save & Replace"),
            tr_ui("Replace the original clip? This cannot be undone."),
            tr_ui("Replace"),
            tr_ui("Cancel"),
        );
        match answer {
            Some(true) => save(state, &page, true, now_secs),
            Some(false) => state.trim_replace_confirm = None,
            None => {}
        }
    }
    if state.edit_discard_prompt_open {
        let name = friendly_clip_title(&page.clip.title, &page.clip.game);
        let answer = dialog(
            ctx,
            "v1_discard",
            tr_ui("Discard your changes?"),
            &tr_ui("You edited {} but didn't save it. The original clip stays the same.").replace("{}", &name),
            tr_ui("Discard"),
            tr_ui("Keep Editing"),
        );
        if let Some(discard) = answer {
            state.edit_discard_prompt_open = false;
            if discard {
                let to = ctx.data(|d| d.get_temp::<Leave>(Id::new("v1_leave_to")));
                leave_now(ctx, state, to.unwrap_or(Leave::Close(None)));
            }
        }
    }
}

pub fn render_leaving(ctx: &egui::Context, state: &mut RewindUiState) {
    let Some(flown) = motion::flown(ctx, None) else {
        return;
    };
    let thumb = state
        .snapshot
        .clips
        .iter()
        .find(|c| c.id == flown.clip)
        .map(|c| c.thumb_path.clone());
    let Some(texture) = thumb.and_then(|path| state.get_or_load_thumbnail(ctx, &path)) else {
        return;
    };
    flight_painter(ctx).add(egui::epaint::RectShape {
        rect: flown.rect,
        rounding: Rounding::same(flight_radius(&flown, video_round())),
        fill: flight_tint(&flown),
        stroke: Stroke::NONE,
        blur_width: 0.0,
        fill_texture_id: texture.id(),
        uv: flight_uv(&flown, &texture),
    });
}

fn flight_painter(ctx: &egui::Context) -> egui::Painter {
    let layer = egui::LayerId::new(Order::Foreground, Id::new("v1_flight"));
    ctx.layer_painter(layer).with_clip_rect(page_rect(ctx))
}

fn flight_radius(flown: &motion::Flown, landed: f32) -> f32 {
    if flown.from_card {
        egui::lerp(library::picture_round()..=landed, flown.t)
    } else {
        landed
    }
}

fn flight_tint(flown: &motion::Flown) -> Color32 {
    if flown.from_card {
        Color32::WHITE
    } else {
        Color32::WHITE.gamma_multiply(flown.t)
    }
}

fn flight_uv(flown: &motion::Flown, texture: &TextureHandle) -> Rect {
    let full = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    if flown.from_card {
        medal_cover_uv(texture.size_vec2(), flown.card.size()).lerp_towards(&full, flown.t)
    } else {
        full
    }
}

fn mode_opacity(ui: &Ui, state: &RewindUiState) -> f32 {
    let mode = i32::from(state.modal_editor_open);
    motion::swap(ui.ctx(), Id::new("v1_clip_mode"), mode, motion::QUICK).0
}

fn header(ui: &mut Ui, state: &mut RewindUiState, page: &Page, area: Rect, now_secs: f64) {
    let clip = page.clip;
    let cy = area.top() + 20.0;
    let editing = state.modal_editor_open;
    let back = Rect::from_min_size(area.min, Vec2::splat(40.0));
    let label = tr_ui(if editing { "Close editor" } else { "Back to library" });
    let hit = round_button(ui, back, Id::new("v1_clip_back"), Icon::ChevronLeft, label);
    if hit.clicked() {
        leave(ui.ctx(), state, if editing { Leave::Player } else { Leave::Close(None) });
    }
    tip(hit.resp, label, "Esc");

    let x = area.left() + 48.0 + NAME_PAD;
    let caption = editing.then(|| {
        tr_ui(if edited(state, page.dur()) { "Edited, not saved" } else { "Editing" })
    });
    let extra = match caption {
        Some(text) => text_w(ui, text, body_font()) + 14.0,
        None => NAME_PAD + 48.0,
    };
    let room = (area.right() - x - extra).max(60.0);
    let field = |w: f32| Rect::from_min_size(Pos2::new(x - NAME_PAD, area.top()), Vec2::new(w + 2.0 * NAME_PAD, 40.0));
    let place = if state.rename_editing && !editing {
        let w = text_w(ui, &state.rename_buf, font(NAME_SIZE, Weight::SemiBold)) + 4.0;
        let place = field(w.clamp(60.0, room));
        name_field(ui, state, clip, place, NAME_SIZE, now_secs);
        place
    } else {
        let name = friendly_clip_title(&clip.title, &clip.game);
        let galley = title_galley(ui, &name, NAME_SIZE, 0.0, Weight::SemiBold, room);
        let place = field(galley.size().x);
        if caption.is_none() {
            let hit = click(ui, place, Id::new("v1_clip_rename"), tr_ui("Rename"), true);
            let fill = hit.fill(glass(surface_2())).gamma_multiply(hit.hover);
            ui.painter().rect_filled(place, Rounding::same(20.0), fill);
            if hit.clicked() {
                start_rename(state, clip);
            }
            tip(hit.resp.on_hover_cursor(egui::CursorIcon::Text), tr_ui("Rename"), "");
        }
        paint_galley(ui, x, cy - NAME_LIFT, galley);
        place
    };
    if let Some(caption) = caption {
        text_left(ui, place.right() - NAME_PAD + 14.0, cy, caption, body_font(), ink_muted());
        return;
    }
    let star = Rect::from_min_size(Pos2::new(place.right() + 8.0, area.top()), Vec2::splat(40.0));
    star_button(ui, state, clip, star, now_secs);
}

fn name_field(ui: &mut Ui, state: &mut RewindUiState, clip: &ClipRecord, rect: Rect, size: f32, now_secs: f64) {
    ui.painter()
        .rect(rect, Rounding::same(pick(20.0, 10.0)), canvas(), Stroke::new(1.0_f32, ink_muted()));
    let place = rect
        .shrink2(Vec2::new(NAME_PAD, 0.0))
        .translate(Vec2::new(0.0, pick(-NAME_LIFT, 0.0)));
    let mut layouter = rtl::layouter(font(size, Weight::SemiBold), Some(ink()));
    let edit = TextEdit::singleline(&mut state.rename_buf)
        .frame(false)
        .margin(Margin::ZERO)
        .vertical_align(Align::Center)
        .font(font(size, Weight::SemiBold))
        .text_color(ink())
        .layouter(&mut layouter);
    let resp = rtl::field(ui, |ui| ui.put(place, edit));
    if state.editor_rename_just_opened {
        resp.request_focus();
        state.editor_rename_just_opened = false;
    } else if resp.lost_focus() || !resp.has_focus() {
        state.rename_editing = false;
        let title = state.rename_buf.trim().to_owned();
        let cancelled = ui.input(|i| i.key_pressed(Key::Escape));
        if !cancelled && !title.is_empty() && title != clip.title {
            state.dispatch_ipc(IpcRequest::RenameClip { id: clip.id, title }, now_secs);
        }
    }
}

fn rename_pencil(ui: &Ui, state: &mut RewindUiState, clip: &ClipRecord, rect: Rect) {
    let hit = click(ui, rect, Id::new("v1_clip_rename"), tr_ui("Rename"), true);
    icon_at(ui, rect.center(), 16.0, Icon::Edit, hit.muted_to_ink());
    if hit.clicked() {
        start_rename(state, clip);
    }
    tip(hit.resp, tr_ui("Rename"), "");
}

fn start_rename(state: &mut RewindUiState, clip: &ClipRecord) {
    state.rename_buf = clip.title.clone();
    state.rename_editing = true;
    state.editor_rename_just_opened = true;
}

fn star_button(ui: &Ui, state: &mut RewindUiState, clip: &ClipRecord, rect: Rect, now_secs: f64) {
    let (icon, label) = if clip.favorite {
        (Icon::StarFilled, tr_ui("Unfavorite"))
    } else {
        (Icon::Star, tr_ui("Favorite"))
    };
    let id = Id::new("v1_clip_star");
    let hit = if refresh() {
        let hit = square_button(ui, rect, id, icon, label);
        if clip.favorite {
            icon_at(ui, rect.center(), 15.0, icon, GOLD);
        }
        hit
    } else {
        round_button(ui, rect, id, icon, label)
    };
    if hit.clicked() {
        state.dispatch_ipc(IpcRequest::ToggleFavorite { id: clip.id }, now_secs);
    }
    tip(hit.resp, label, "");
}

fn square_button(ui: &Ui, rect: Rect, id: Id, icon: Icon, label: &str) -> Hit {
    let hit = click(ui, rect, id, label, true);
    ui.painter()
        .rect_filled(rect, Rounding::same(9.0), hit.fill(glass(surface_2())));
    icon_at(ui, rect.center(), 15.0, icon, ink());
    hit
}

fn quality(clip: &ClipRecord) -> String {
    if clip.fps > 0 {
        format!("{} {}fps", clip.resolution_badge(), clip.fps)
    } else {
        clip.resolution_badge()
    }
}

fn clicked_outside(ui: &Ui, panel: Rect, card: Rect) -> bool {
    let mouse_only = |drag| Sense { click: true, drag, focusable: false };
    let around = ui.interact(panel, Id::new("v1_clip_around"), mouse_only(false));
    ui.interact(card, Id::new("v1_clip_card"), mouse_only(true));
    let closes_popup = Id::new("v1_clip_around_popup");
    if ui.input(|i| i.pointer.primary_pressed()) {
        let open = popup_was_open(ui.ctx());
        ui.data_mut(|d| d.insert_temp(closes_popup, open));
    }
    around.clicked() && !ui.data(|d| d.get_temp::<bool>(closes_popup)).unwrap_or(false)
}

fn refreshed(ui: &mut Ui, state: &mut RewindUiState, page: &Page, panel: Rect, now_secs: f64) {
    let roomy = panel.width() >= 1100.0;
    let (margin, pad, beside) = if roomy { (40.0, 24.0, 90.0) } else { (24.0, 16.0, 62.0) };
    let card = panel.shrink2(Vec2::new(margin, if roomy { 24.0 } else { 16.0 }));
    if clicked_outside(ui, panel, card) {
        leave(ui.ctx(), state, Leave::Close(None));
    }
    ui.painter().rect_filled(card, Rounding::same(20.0), glass(surface_1()));
    let inner = card.shrink2(Vec2::new(pad, pad - 4.0));
    refresh_header(ui, state, page, inner, now_secs);
    let editing = state.modal_editor_open;
    let footer = Rect::from_min_max(Pos2::new(inner.left(), inner.bottom() - 36.0), inner.max);
    let mut middle = Rect::from_min_max(
        Pos2::new(inner.left(), inner.top() + 44.0),
        Pos2::new(inner.right(), footer.top() - 14.0),
    );
    let rows = Rows::new(page.tracks.len());
    let board = editing.then(|| {
        let h = rows.height().min((middle.height() - 164.0).max(rows.top + 44.0));
        let area = Rect::from_min_max(Pos2::new(middle.left(), middle.bottom() - h), middle.max);
        middle.max.y = area.top() - 14.0;
        area
    });
    let place = middle.shrink2(Vec2::new(beside, 0.0));
    let player = rtl::begin_ltr(ui, inner.x_range());
    let video = paint_video(ui, state, page, place);
    ui.multiply_opacity(mode_opacity(ui, state));
    shade(ui, video, video_round());
    let bar_space = 58.0_f32.min(video.height());
    video_click(ui, state, video.with_max_y(video.bottom() - bar_space));
    let x = video.shrink2(Vec2::new(16.0, 0.0)).x_range();
    let bar = Rect::from_x_y_ranges(x, video.bottom() - 52.0..=video.bottom() - 38.0);
    progress(ui, state, bar, page.dur(), now_secs);
    controls(ui, state, x, video.bottom() - 21.0, page.dur(), now_secs);

    for (label, key, icon, to, x) in [
        ("Previous", "←", Icon::ChevronLeft, page.prev, middle.left() + 23.0),
        ("Next", "→", Icon::ChevronRight, page.next, middle.right() - 23.0),
    ] {
        let rect = Rect::from_center_size(Pos2::new(x, middle.center().y), Vec2::splat(46.0));
        let hit = click(ui, rect, Id::new(("v1_clip_nav", label)), tr_ui(label), to.is_some());
        let dim = if to.is_some() { 1.0 } else { 0.4 };
        let fill = hit.fill(on_card(surface_2())).gamma_multiply(dim);
        ui.painter().circle_filled(rect.center(), 23.0, fill);
        icon_at(ui, rect.center(), 16.0, icon, ink().gamma_multiply(dim));
        if let (true, Some(id)) = (hit.clicked(), to) {
            leave(ui.ctx(), state, Leave::Clip(id));
        }
        tip(hit.resp, tr_ui(label), key);
    }
    if let Some(area) = board {
        timeline(ui, state, page, area, rows, 0.0, now_secs);
    }
    rtl::end_ltr(ui, player, Rect::from_x_y_ranges(inner.x_range(), middle.top()..=footer.top()));
    refresh_footer(ui, state, page, footer, now_secs);
}

fn refresh_header(ui: &mut Ui, state: &mut RewindUiState, page: &Page, inner: Rect, now_secs: f64) {
    let clip = page.clip;
    let cy = inner.top() + 15.0;
    let square = |x: f32| Rect::from_center_size(Pos2::new(x + 15.0, cy), Vec2::splat(30.0));
    let close = square(inner.right() - 30.0);
    let label = tr_ui("Close");
    let hit = square_button(ui, close, Id::new("v1_clip_back"), Icon::Close, label);
    if hit.clicked() {
        leave(ui.ctx(), state, Leave::Close(None));
    }
    tip(hit.resp, label, "Esc");

    let tag = format!("{} • {}", clip.game, clip_age(clip));
    let tag = fit_text_width(ui.painter(), &tag, caption_font(), 220.0);
    let w = text_w(ui, &tag, caption_font()) + 40.0;
    let chip = Rect::from_min_size(Pos2::new(inner.left(), cy - 13.0), Vec2::new(w, 26.0));
    ui.painter().rect_filled(chip, Rounding::same(8.0), on_card(surface_2()));
    let icon = Rect::from_center_size(Pos2::new(chip.left() + 15.0, cy), Vec2::splat(16.0));
    game_icon(ui, state, icon, &clip.game, 4.0);
    text_left(ui, chip.left() + 30.0, cy, &tag, caption_font(), ink_muted());

    let event = clip.event_label.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let mut facts = format!("{} • {}", quality(clip), format_file_size(clip.size_bytes));
    if clip.auto_clip {
        facts = format!("{} • {facts}", tr_ui(event.unwrap_or("Auto Clip")));
    }
    let facts_w = text_w(ui, &facts, caption_font());
    let x = chip.right() + 16.0;
    let buttons = 112.0;
    let full = close.left() - 16.0 - x - buttons;
    let show_facts = full - facts_w > 140.0;
    let room = if show_facts { full - facts_w } else { full }.max(40.0);
    if state.rename_editing && !state.modal_editor_open {
        let rect = Rect::from_center_size(
            Pos2::new(x + room.min(380.0) * 0.5, cy),
            Vec2::new(room.min(380.0), 32.0),
        );
        name_field(ui, state, clip, rect, 14.0, now_secs);
        return;
    }
    let name = friendly_clip_title(&clip.title, &clip.game);
    let name = text_fit(ui, x, cy, &name, font(15.0, Weight::SemiBold), ink(), room);
    let mut right = name.right() + 6.0;
    if !state.modal_editor_open {
        rename_pencil(ui, state, clip, square(right).shrink(1.0));
        right += 34.0;
    }
    star_button(ui, state, clip, square(right), now_secs);
    let folder = square(right + 36.0);
    let label = tr_ui("Show folder location");
    let hit = square_button(ui, folder, Id::new("v1_clip_folder"), Icon::Folder, label);
    if hit.clicked() {
        reveal_clip_with_toast(state, &clip.file_path, now_secs);
    }
    tip(hit.resp, label, "");
    if show_facts {
        text_left(ui, folder.right() + 14.0, cy, &facts, caption_font(), ink_muted());
    }
}

fn refresh_footer(ui: &mut Ui, state: &mut RewindUiState, page: &Page, row: Rect, now_secs: f64) {
    let clip = page.clip;
    let editing = state.modal_editor_open;
    let at = |x: f32, w: f32| Rect::from_min_size(Pos2::new(x, row.top()), Vec2::new(w, row.height()));
    let mut right = row.right();
    if editing {
        let changed = edited(state, page.dur());
        for (label, look, overwrite) in [
            ("Save as Copy", Look::Primary, false),
            ("Save & Replace", Look::OnCard, true),
        ] {
            let icon = left_icon(if overwrite { Icon::Check } else { Icon::Copy });
            let w = button_w(ui, icon, tr_ui(label));
            right -= w;
            let id = Id::new(("v1_save", overwrite));
            if button_at(ui, at(right, w), id, look, icon, tr_ui(label), changed).clicked() {
                if overwrite {
                    state.trim_replace_confirm = Some(clip.id);
                } else {
                    save(state, page, false, now_secs);
                }
            }
            right -= 8.0;
        }
    } else if state.snapshot.config.clip_editor_enabled {
        let icon = left_icon(Icon::Edit);
        let label = tr_ui("Edit");
        let w = button_w(ui, icon, label).max(100.0);
        right -= w;
        if button_at(ui, at(right, w), Id::new("v1_open_editor"), Look::Primary, icon, label, true).clicked() {
            open_editor(state);
        }
        right -= 8.0;
    }

    let copy = left_icon(Icon::Copy);
    let trash = left_icon(Icon::Trash);
    let copy_w = button_w(ui, copy, tr_ui("Copy Video"));
    let trash_w = button_w(ui, trash, tr_ui("Delete"));
    if clip.cloud_local_deleted {
        let mut x = row.left();
        if let Some(url) = clip.cloud_url.as_deref() {
            let open_lbl = tr_ui("Open Cloud Link");
            let open_w = button_w(ui, left_icon(Icon::Export), open_lbl).max(120.0);
            if button_at(
                ui,
                at(x, open_w),
                Id::new("v1_clip_open_cloud"),
                Look::Primary,
                left_icon(Icon::Export),
                open_lbl,
                true,
            )
            .clicked()
            {
                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
            }
            x += open_w + 12.0;
        }
        let id = Id::new(("v1_clip_delete", clip.id));
        if hold_button_at(ui, at(x, trash_w), id, trash, tr_ui("Delete"), on_card(surface_2())) {
            delete_clip_from_modal(ui.ctx(), state, clip.id, page.next, page.prev, now_secs);
        }
        return;
    }
    let cloud_on = state.snapshot.config.cloud.enabled;
    let cloud_uploading = state.snapshot.cloud_uploading_clip == Some(clip.id)
        || state.cloud.uploading_clip_id == Some(clip.id);
    let cloud_lbl = if cloud_uploading {
        format!("{}%", state.snapshot.cloud_upload_percent)
    } else if clip.cloud_url.is_some() {
        tr_ui("Copy Link").to_owned()
    } else {
        tr_ui("Upload").to_owned()
    };
    let cloud_w = if cloud_on {
        button_w(ui, left_icon(Icon::Export), &cloud_lbl) + 8.0
    } else {
        0.0
    };
    let export_w = (right - row.left() - copy_w - trash_w - cloud_w - 33.0).clamp(96.0, 166.0);
    let look = Look::OnCard;
    if button_at(ui, at(row.left(), copy_w), Id::new("v1_clip_copy"), look, copy, tr_ui("Copy Video"), true).clicked() {
        copy_video(state, page, now_secs);
    }
    let whole = state.trim_start_secs <= 0.05 && page.dur() - state.trim_end_secs <= 0.05;
    let trim = (!whole).then_some((state.trim_start_secs, state.trim_end_secs));
    let export = at(row.left() + copy_w + 8.0, export_w);
    panels::export_button(ui, state, clip, trim, export, on_card(surface_2()), now_secs);
    let mut x = export.right() + 8.0;
    if cloud_on {
        let cw = cloud_w - 8.0;
        if button_at(
            ui,
            at(x, cw),
            Id::new(("v1_clip_cloud", clip.id)),
            Look::OnCard,
            left_icon(Icon::Export),
            &cloud_lbl,
            !cloud_uploading,
        )
        .clicked()
        {
            if let Some(url) = clip.cloud_url.clone() {
                ui.ctx().copy_text(url);
                state.status_banner = Some(("Cloud link copied".to_owned(), now_secs));
            } else {
                state.cloud_start_upload(clip.id, now_secs);
            }
        }
        x += cw + 8.0;
    }
    x += 4.5;
    let mark = Stroke::new(1.0_f32, hairline());
    ui.painter()
        .vline(x, row.center().y - 9.0..=row.center().y + 9.0, mark);
    let id = Id::new(("v1_clip_delete", clip.id));
    if hold_button_at(ui, at(x + 12.5, trash_w), id, trash, tr_ui("Delete"), on_card(surface_2())) {
        delete_clip_from_modal(ui.ctx(), state, clip.id, page.next, page.prev, now_secs);
    }
}

fn stage(ui: &mut Ui, state: &mut RewindUiState, page: &Page, body: Rect, left: Rect, now_secs: f64) {
    let editing = state.modal_editor_open;
    let top = body.top() + HEADER_H;
    let rows = Rows::new(page.tracks.len());
    let board_h = rows.height().min((body.height() - 246.0).max(218.0));
    let board = Rect::from_min_max(Pos2::new(left.left(), body.bottom() - board_h), left.max);
    let wide = top + left.width() * 9.0 / 16.0;
    let split = if editing { board.top() - 16.0 } else { wide.min(body.bottom()) };
    let place = Rect::from_min_max(Pos2::new(left.left(), top), Pos2::new(left.right(), split.max(top + 80.0)));
    let panel = body.with_min_x(body.right() - PANEL_W);
    let moving = |id: &str, to: Rect| motion::glide(ui, Id::new(id), editing, to);
    let card = moving("v1_clip_card_place", place);
    let away = board.translate(Vec2::new(board.width() + GAP, 0.0));
    let slid = moving("v1_timeline_place", if editing { board } else { away });

    ui.painter().rect_filled(card, Rounding::same(20.0), glass(surface_1()));
    ui.painter().rect_filled(panel, Rounding::same(20.0), glass(surface_1()));
    let player = rtl::begin_ltr(ui, card.x_range());
    let video = paint_video(ui, state, page, place);
    let video = motion::glide(ui, Id::new("v1_video_place"), editing, video);
    let gap = (video.left() - card.left()).max(card.bottom() - video.bottom());
    let wheel_ok = !state.edit_discard_prompt_open && state.cloud_delete.is_none() && !state.rename_editing;
    wheel_volume(ui, state, video, video, wheel_ok, now_secs);
    let alpha = if editing { 1.0 } else { controls_alpha(ui, state, video, now_secs) };
    let covered = if alpha > 0.01 { CONTROLS_H.min(video.height()) } else { 0.0 };
    video_click(ui, state, video.with_max_y(video.bottom() - covered));
    if covered > 0.0 {
        ui.scope(|ui| {
            ui.multiply_opacity(alpha);
            shade(ui, video, (20.0 - gap).max(0.0));
            let x = video.shrink2(Vec2::new(16.0, 0.0)).x_range();
            let bar = Rect::from_x_y_ranges(x, video.bottom() - 52.0..=video.bottom() - 38.0);
            progress(ui, state, bar, page.dur(), now_secs);
            controls(ui, state, x, video.bottom() - 21.0, page.dur(), now_secs);
        });
    }
    rtl::end_ltr(ui, player, card);

    let coming = ((slid.left() - board.left()) / (away.left() - board.left())).clamp(0.0, 1.0);
    let row = Rect::from_min_max(Pos2::new(left.left(), wide + 16.0), left.max);
    if row.height() >= *NEXT_H.start() && coming > 0.0 {
        let row = row.with_max_y(row.bottom().min(row.top() + *NEXT_H.end()));
        let gone = (left.right() - ui.clip_rect().left()) * (1.0 - coming);
        let mut lane = ui.new_child(egui::UiBuilder::new().max_rect(row));
        if motion::reduced() {
            lane.multiply_opacity(mode_opacity(ui, state));
        }
        up_next(&mut lane, state, page, row.translate(Vec2::new(-gone, 0.0)), 1.0 - coming);
    }

    if slid.left() < left.right() {
        let mut lane = ui.new_child(egui::UiBuilder::new().max_rect(slid));
        lane.set_clip_rect(ui.clip_rect().intersect(Rect::everything_left_of(left.right())));
        if motion::reduced() {
            lane.multiply_opacity(mode_opacity(ui, state));
        }
        let editor = rtl::begin_ltr(&lane, board.x_range());
        timeline(&mut lane, state, page, slid, rows, coming, now_secs);
        if !editing {
            lane.interact(slid, Id::new("v1_timeline_leaving"), Sense::click_and_drag());
        }
        rtl::end_ltr(&lane, editor, board);
    }
    side_panel(ui, state, page, panel, now_secs);
}

#[derive(Clone, Copy)]
struct Shown {
    open: i64,
    first: usize,
    target: f32,
    scroll: motion::Spring,
    time: f64,
}

fn next_card_size(row_h: f32) -> Vec2 {
    let h = row_h - 2.0 * NEXT_GAP;
    Vec2::new((h * 1.92).round(), h)
}

fn whole_cards(lane_w: f32, card_w: f32) -> usize {
    (((lane_w + NEXT_GAP) / (card_w + NEXT_GAP)) as usize).max(1)
}

fn up_next(ui: &mut Ui, state: &mut RewindUiState, page: &Page, area: Rect, leaving: f32) {
    let clips = state.filtered_clips();
    let Some(at) = clips.iter().position(|c| c.id == page.clip.id) else {
        return;
    };
    let count = clips.len();
    let same_game = clips.iter().all(|c| c.game == page.clip.game);
    let size = next_card_size(area.height());
    let step = size.x + NEXT_GAP;
    let lane = Rect::from_min_max(
        Pos2::new(area.left() + NEXT_NAMES_W, area.top()),
        Pos2::new(area.right() - NEXT_GAP, area.bottom()),
    );
    let whole = whole_cards(lane.width(), size.x);
    let enabled = !state.modal_editor_open && !state.edit_discard_prompt_open && state.cloud_delete.is_none();
    let last = count.saturating_sub(whole);
    let end = (count as f32 * step - NEXT_GAP - lane.width()).max(0.0);
    let now = ui.ctx().input(|i| i.time);
    let id = Id::new("v1_up_next");
    let mut shown = match ui.data(|d| d.get_temp::<Shown>(id)) {
        Some(prev) if prev.open == page.clip.id => prev,
        Some(prev) if (now - prev.time) < 0.25 => {
            let first = at.min(last);
            let target = (first as f32 * step).min(end);
            Shown {
                open: page.clip.id,
                first,
                target,
                scroll: prev.scroll,
                time: prev.time,
            }
        }
        _ => {
            let first = at.min(last);
            let target = (first as f32 * step).min(end);
            Shown {
                open: page.clip.id,
                first,
                target,
                scroll: motion::Spring::still(target),
                time: now,
            }
        }
    };
    shown.first = shown.first.min(last);
    shown.target = shown.target.clamp(0.0, end);

    let on_strip = enabled
        && ui.ctx().input(|i| i.pointer.hover_pos()).is_some_and(|p| {
            area.contains(p) && ui.ctx().layer_id_at(p).is_none_or(|l| l == ui.layer_id())
        });
    if on_strip && end > 0.0 {
        let delta = ui.ctx().input_mut(|i| {
            let raw = i.raw_scroll_delta;
            let d = if raw.x.abs() > raw.y.abs() { raw.x } else { raw.y };
            if d.abs() > 0.01 {
                i.raw_scroll_delta = Vec2::ZERO;
                i.smooth_scroll_delta = Vec2::ZERO;
            }
            d
        });
        if delta.abs() > 0.01 {
            shown.target = (shown.target - delta * 1.65).clamp(0.0, end);
            shown.first = ((shown.target / step).round() as usize).min(last);
        }
    }

    ui.painter().rect_filled(area, Rounding::same(20.0), glass(surface_1()));
    let x = area.left() + 15.0;
    let room = NEXT_NAMES_W - 25.0;
    let title = title_galley(ui, tr_ui("Up Next"), 15.0, -0.01, Weight::SemiBold, room);
    paint_galley(ui, x, area.top() + 20.0, title);
    let about = if same_game {
        tr_ui("{} clips").replace("{}", &page.clip.game)
    } else {
        tr_ui("All Clips").to_owned()
    };
    if area.height() >= 84.0 {
        text_fit(ui, x, area.top() + 39.0, &about, micro_font(), ink_muted(), room);
    }

    let first = shown.first;
    let cy = area.bottom() - 25.0;
    for (n, icon, label, to, active) in [
        (0, Icon::ChevronLeft, "Show earlier clips", first.saturating_sub(whole), shown.target > 1.0),
        (1, Icon::ChevronRight, "Show more clips", (first + whole).min(last), shown.target < end - 1.0),
    ] {
        let rect = Rect::from_center_size(Pos2::new(x + 13.0 + 32.0 * n as f32, cy), Vec2::splat(26.0));
        let can = active && enabled;
        let hit = click(ui, rect, id.with(label), tr_ui(label), can);
        let dim = if active { 1.0 } else { 0.4 };
        let fill = hit.fill(on_card(surface_3())).gamma_multiply(dim);
        ui.painter().circle_filled(rect.center(), 13.0, fill);
        icon_at(ui, rect.center(), 13.0, icon, ink().gamma_multiply(dim));
        if hit.clicked() {
            shown.first = to;
            shown.target = (to as f32 * step).min(end);
        }
        tip(hit.resp, tr_ui(label), "");
    }
    let place = format!("{} / {count}", at + 1);
    text_fit(ui, x + 68.0, cy, &place, micro_font(), ink_muted(), lane.left() - 6.0 - x - 68.0);

    let dt = ((now - shown.time) as f32)
        .min(ui.ctx().input(|i| i.stable_dt))
        .clamp(0.0, 0.05);
    shown.time = now;
    if motion::reduced() {
        shown.scroll = motion::Spring::still(shown.target);
    } else if shown.scroll.step(shown.target, 0.25, dt) {
        ui.ctx().request_repaint();
    }
    let scrolled = shown.scroll.at.clamp(0.0, end);
    ui.data_mut(|d| d.insert_temp(id, shown));

    let from = (scrolled / step).max(0.0) as usize;
    let until = (((scrolled + lane.width()) / step).ceil() as usize).min(count);
    let cards: Vec<ClipRecord> = clips[from.min(until)..until].iter().map(|&c| c.clone()).collect();
    let mut cards_ui = ui.new_child(egui::UiBuilder::new().max_rect(lane));
    cards_ui.set_clip_rect(ui.clip_rect().intersect(lane.expand2(Vec2::new(2.0, 0.0))));
    for (i, clip) in cards.iter().enumerate() {
        let ahead = leaving * 60.0 * i as f32;
        let left = lane.left() + (from + i) as f32 * step - scrolled + ahead;
        let place = Rect::from_min_size(Pos2::new(left, area.top() + NEXT_GAP), size);
        let seen = place.intersect(lane).width().max(0.0) / size.x;
        cards_ui.scope(|ui| {
            ui.multiply_opacity(seen);
            next_card(ui, state, clip, place, clip.id == page.clip.id, enabled);
        });
    }
}

pub fn wheel_volume(
    ui: &Ui,
    state: &mut RewindUiState,
    hit: Rect,
    hud_rect: Rect,
    enabled: bool,
    now_secs: f64,
) {
    let on_player = enabled
        && !ui.ctx().is_using_pointer()
        && ui.ctx().input(|i| i.pointer.hover_pos()).is_some_and(|p| {
            hit.contains(p) && ui.ctx().layer_id_at(p).is_none_or(|l| l == ui.layer_id())
        });
    if on_player {
        let mut notches = 0.0_f32;
        ui.ctx().input_mut(|i| {
            for ev in &i.events {
                if let egui::Event::MouseWheel { unit, delta, .. } = ev {
                    if delta.y.abs() <= 0.0001 {
                        continue;
                    }
                    notches += match unit {
                        egui::MouseWheelUnit::Line => delta.y,
                        egui::MouseWheelUnit::Page => delta.y.signum(),
                        egui::MouseWheelUnit::Point => delta.y / 40.0,
                    };
                }
            }
            if notches.abs() > 0.0001 {
                i.raw_scroll_delta.y = 0.0;
                i.smooth_scroll_delta.y = 0.0;
            }
        });
        let rem_id = Id::new("player_vol_wheel_rem");
        let steps = if notches.abs() > 0.0001 {
            ui.ctx().data_mut(|d| {
                let rem = d.get_temp_mut_or_insert_with(rem_id, || 0.0_f32);
                if *rem * notches < 0.0 {
                    *rem = 0.0;
                }
                *rem += notches;
                let s = rem.trunc() as i32;
                *rem -= s as f32;
                s
            })
        } else {
            0
        };
        if steps != 0 {
            let base = if state.player_muted { 0.0 } else { state.player_volume };
            let slot = ((base * 20.0).round() as i32 + steps).clamp(0, 20);
            state.player_volume = slot as f32 * 0.05;
            state.player_muted = slot == 0;
            ui.ctx().data_mut(|d| {
                d.insert_temp(Id::new("v1_controls_used"), now_secs);
                d.insert_temp(Id::new("player_vol_osd"), (now_secs, slot * 5));
                if let Some(cid) = state.selected_clip_id {
                    d.insert_temp(Id::new(("player_hud_active", cid)), now_secs);
                }
            });
        }
    }

    let osd_id = Id::new("player_vol_osd");
    if let Some((at, pct)) = ui.ctx().data(|d| d.get_temp::<(f64, i32)>(osd_id)) {
        let age = (now_secs - at).max(0.0) as f32;
        if age < 1.15 && hud_rect.width() >= 120.0 && hud_rect.height() >= 80.0 {
            let fade = if age < 0.85 { 1.0 } else { ((1.15 - age) / 0.30).clamp(0.0, 1.0) };
            let text = format!("{pct}%");
            let font = label_font();
            let tw = text_w(ui, &text, font.clone());
            let pill = Rect::from_center_size(
                Pos2::new(hud_rect.center().x, hud_rect.top() + 34.0),
                Vec2::new(tw + 44.0, 30.0),
            );
            ui.painter().rect_filled(pill, Rounding::same(15.0), black(0.76 * fade));
            ui.painter().rect_stroke(
                pill,
                Rounding::same(15.0),
                Stroke::new(1.0_f32, Color32::WHITE.gamma_multiply(0.14 * fade)),
            );
            icon_at(
                ui,
                Pos2::new(pill.left() + 18.0, pill.center().y),
                15.0,
                if pct == 0 { Icon::SoundOff } else { Icon::SoundOn },
                ink().gamma_multiply(fade),
            );
            text_left(
                ui,
                pill.left() + 31.0,
                pill.center().y,
                &text,
                font,
                ink().gamma_multiply(fade),
            );
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f32(
                if age < 0.85 { (0.85 - age).max(0.016) } else { 0.016 },
            ));
        }
    }
}

fn next_card(ui: &mut Ui, state: &mut RewindUiState, clip: &ClipRecord, place: Rect, open: bool, enabled: bool) {
    let id = Id::new(("v1_next_card", clip.id));
    let title = friendly_clip_title(&clip.title, &clip.game);
    let hit = click(ui, place, id, &title, enabled);
    let round = 12.0;
    let art = state.get_or_load_thumbnail(ui.ctx(), &clip.thumb_path);
    let tint = loaded(ui, id, art.is_some());
    if tint != Color32::WHITE {
        ui.painter().rect_filled(place, Rounding::same(round), surface_2());
    }
    if let Some(art) = art {
        let uv = medal_cover_uv(art.size_vec2(), place.size());
        picture(ui, art.id(), place, round, uv, tint);
    }
    shade(ui, place, round);
    if hit.hover > 0.0 && !open {
        let light = Color32::WHITE.gamma_multiply(0.12 * hit.hover);
        ui.painter().rect_filled(place, Rounding::same(round), light);
    }
    let cy = place.bottom() - 17.0;
    let length = clip.duration_str();
    let length_w = text_w(ui, &length, micro_font()) + 10.0;
    let chip = Rect::from_center_size(
        Pos2::new(place.right() - 8.0 - length_w * 0.5, cy),
        Vec2::new(length_w, 18.0),
    );
    ui.painter().rect_filled(chip, Rounding::same(5.0), black(0.75));
    ui.painter().text(chip.center(), egui::Align2::CENTER_CENTER, length, micro_font(), ink());
    let x = place.left() + 10.0;
    text_fit(ui, x, cy, &title, micro_font(), ink(), chip.left() - 6.0 - x);
    if open {
        let text = tr_ui("Playing");
        let w = text_w(ui, text, micro_font()) + 25.0;
        let badge = Rect::from_min_size(place.min + Vec2::splat(8.0), Vec2::new(w, 19.0));
        ui.painter().rect_filled(badge, Rounding::same(9.5), black(0.75));
        ui.painter().circle_filled(Pos2::new(badge.left() + 9.5, badge.center().y), 2.5, success());
        text_left(ui, badge.left() + 17.0, badge.center().y, text, micro_font(), ink());
        let edge = Stroke::new(2.0_f32, ink());
        ui.painter().rect_stroke(place.expand(1.0), Rounding::same(round + 1.0), edge);
    } else if hit.clicked() {
        leave(ui.ctx(), state, Leave::Clip(clip.id));
    }
    tip(hit.resp, &title, &format!("{} · {}", clip.game, clip_age(clip)));
}

fn controls_alpha(ui: &Ui, state: &RewindUiState, video: Rect, now_secs: f64) -> f32 {
    let id = Id::new("v1_controls_used");
    let ctx = ui.ctx();
    let moved = ctx.input(|i| i.pointer.delta() != Vec2::ZERO || i.pointer.any_down());
    let on_video = ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| video.contains(p));
    let on_bar = on_video && ui.rect_contains_pointer(video.with_min_y(video.bottom() - CONTROLS_H));
    let focused = [
        "v1_play",
        "v1_player_mute",
        "v1_player_volume",
        "v1_progress",
        "v1_bookmark",
        "v1_fullscreen",
    ]
        .iter()
        .any(|name| ctx.memory(|m| m.has_focus(Id::new(name))));
    let busy = !state.player_playing
        || on_bar
        || focused
        || state.controller_nav.player_controls_focus
        || ctx.is_using_pointer()
        || (on_video && moved);
    let used = ctx.data_mut(|d| {
        let used = d.get_temp_mut_or_insert_with(id, || now_secs);
        if busy {
            *used = now_secs;
        }
        *used
    });
    let left = CONTROLS_REST_SECS - (now_secs - used);
    if left > 0.0 && !busy {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
    }
    let secs = if left > 0.0 { motion::QUICK } else { 0.3 };
    ctx.animate_bool_with_time(id.with("alpha"), left > 0.0, secs)
}

fn paint_video(ui: &mut Ui, state: &mut RewindUiState, page: &Page, area: Rect) -> Rect {
    use std::sync::atomic::Ordering::{Acquire, Release};
    let ppp = ui.ctx().pixels_per_point().max(0.1);
    let size = state
        .player_zero_copy
        .as_ref()
        .map(|z| [z.width as usize, z.height as usize])
        .or_else(|| state.player_nv12.as_ref().map(|n| [n.width as usize, n.height as usize]))
        .or_else(|| state.player_texture.as_ref().or(page.thumb).map(|t| t.size()))
        .unwrap_or([1920, 1080]);
    let stretch = state.snapshot.config.stretch_clips_16_9;
    let (place, nearest) = preview_fit_and_filter(area, size[0], size[1], ppp, stretch);
    let gap = (place.left() - area.left()).max(place.top() - area.top());
    let radius = pick((20.0 - gap).max(0.0), video_round());
    let flown = motion::flown(ui.ctx(), Some(rtl::swap_side(place, area.x_range())));
    let (rect, radius, painter) = match &flown {
        Some(f) => (f.rect, flight_radius(f, radius), flight_painter(ui.ctx())),
        None => {
            let id = Id::new("v1_video_place");
            let rect = motion::glide(ui, id, state.modal_editor_open, place);
            (rect, radius, ui.painter().clone())
        }
    };
    let zero_copy = state.player_zc_supported.load(Acquire);
    if !zero_copy {
        if let Some(dec) = &state.decoder {
            let cap = if state.is_eco_active() { 1920 } else { 3840 };
            let fit = |points: f32, min: u32| (((points * ppp).ceil() as u32).div_ceil(64) * 64).clamp(min, cap);
            let (w, h) = (fit(place.width(), 256), fit(place.height(), 144));
            let last = state.player_last_target_dims;
            if w.abs_diff(last.0) >= 64 || h.abs_diff(last.1) >= 64 {
                state.player_last_target_dims = (w, h);
                dec.set_target_dims(w, h);
            }
        }
    }
    if let Some(texture) = &mut state.player_texture {
        if nearest != state.player_texture_nearest {
            state.player_texture_nearest = nearest;
            if let Some(frame) = &state.last_player_frame {
                let options = if nearest { TextureOptions::NEAREST } else { TextureOptions::LINEAR };
                texture.set(egui::ImageData::Color(frame.clone()), options);
            }
        }
    }
    let radius_px = radius * ppp;
    if let (true, Some(frame)) = (zero_copy, state.player_zero_copy.clone()) {
        let supported = state.player_zc_supported.clone();
        let paint = eframe::egui_glow::CallbackFn::new(move |info, painter| {
            if !crate::gl_interop::paint_dx11_frame(painter.gl(), &info, &frame, nearest, radius_px) {
                supported.store(false, Release);
            }
        });
        painter.add(egui::PaintCallback {
            rect,
            callback: std::sync::Arc::new(paint),
        });
    } else if let Some(frame) = state.player_nv12.clone() {
        painter.add(crate::wgpu_nv12::paint_nv12_callback(
            rect,
            frame,
            nearest,
            radius_px,
            ui.ctx().clone(),
        ));
    } else if let Some(texture) = state.player_texture.as_ref().or(page.thumb) {
        let full = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        let flying = flown.filter(|_| state.player_texture.is_none());
        painter.add(egui::epaint::RectShape {
            rect,
            rounding: Rounding::same(radius),
            fill: flying.map_or(Color32::WHITE, |f| flight_tint(&f)),
            stroke: Stroke::NONE,
            blur_width: 0.0,
            fill_texture_id: texture.id(),
            uv: flying.map_or(full, |f| flight_uv(&f, texture)),
        });
    }
    if page.loading {
        let id = Id::new("v1_clip_loading");
        let wait = ui.ctx().animate_bool_with_time(id, true, 0.3);
        egui::Spinner::new()
            .color(ink().gamma_multiply(wait))
            .paint_at(ui, Rect::from_center_size(place.center(), Vec2::splat(32.0)));
    }
    place
}

fn shade(ui: &Ui, video: Rect, round: f32) {
    let top = (video.bottom() - 120.0).max(video.top());
    let mut mesh = egui::Mesh::default();
    if round > 0.0 {
        const STEPS: u32 = 8;
        let corner = (0..=STEPS).map(|i| {
            let a = FRAC_PI_2 * i as f32 / STEPS as f32;
            (round * (1.0 - a.cos()), round * (1.0 - a.sin()))
        });
        let left = corner.clone().map(|(dx, up)| (video.left() + dx, up));
        let right = corner.rev().map(|(dx, up)| (video.right() - dx, up));
        for (i, (x, up)) in left.chain(right).enumerate() {
            let y = (video.bottom() - up).max(top);
            let dark = 0.7 * (y - top) / (video.bottom() - top).max(1.0);
            mesh.colored_vertex(Pos2::new(x, top), Color32::TRANSPARENT);
            mesh.colored_vertex(Pos2::new(x, y), black(dark));
            let n = 2 * i as u32;
            if i > 0 {
                mesh.add_triangle(n - 2, n - 1, n);
                mesh.add_triangle(n - 1, n, n + 1);
            }
        }
        ui.painter().add(Shape::mesh(mesh));
        return;
    }
    mesh.colored_vertex(Pos2::new(video.left(), top), Color32::TRANSPARENT);
    mesh.colored_vertex(Pos2::new(video.right(), top), Color32::TRANSPARENT);
    mesh.colored_vertex(video.right_bottom(), black(0.7));
    mesh.colored_vertex(video.left_bottom(), black(0.7));
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(Shape::mesh(mesh));
}

fn set_playing(state: &mut RewindUiState, playing: bool) {
    state.player_playing = playing;
    if let Some(dec) = &state.decoder {
        dec.set_playing(playing);
    }
}

fn video_click(ui: &Ui, state: &mut RewindUiState, video: Rect) {
    let resp = ui
        .interact(video, Id::new("v1_video"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    if resp.double_clicked() {
        state.modal_fullscreen = !state.modal_fullscreen;
    }
    if resp.clicked() {
        set_playing(state, !state.player_playing);
    }
}

const KILL_MARKER_COLOR: Color32 = Color32::from_rgb(244, 63, 94);
pub const BOOKMARK_MARKER_COLOR: Color32 = Color32::from_rgb(250, 204, 21);

pub fn marker_display_label(marker: &rewind::library::ClipMarker) -> String {
    let raw = marker.label.trim();
    if raw.is_empty() {
        let fallback = match marker.kind {
            rewind::library::ClipMarkerKind::Kill => "Kill",
            rewind::library::ClipMarkerKind::Manual => "Bookmark",
        };
        tr_ui(fallback).to_owned()
    } else {
        tr_ui(raw).to_owned()
    }
}

pub fn paint_marker_glyph(
    painter: &egui::Painter,
    center: Pos2,
    kind: rewind::library::ClipMarkerKind,
    hovered: bool,
) {
    let edge = Stroke::new(1.2_f32, Color32::from_rgba_unmultiplied(10, 10, 14, 220));
    match kind {
        rewind::library::ClipMarkerKind::Kill => {
            let r = if hovered { 6.2 } else { 5.0 };
            let pts = vec![
                Pos2::new(center.x, center.y - r),
                Pos2::new(center.x + r, center.y),
                Pos2::new(center.x, center.y + r),
                Pos2::new(center.x - r, center.y),
            ];
            painter.add(Shape::convex_polygon(pts, KILL_MARKER_COLOR, edge));
        }
        rewind::library::ClipMarkerKind::Manual => {
            let w = if hovered { 4.2 } else { 3.4 };
            let top = center.y - if hovered { 6.5 } else { 5.4 };
            let mid = center.y + if hovered { 2.0 } else { 1.4 };
            let bot = center.y + if hovered { 5.5 } else { 4.6 };
            let pts = vec![
                Pos2::new(center.x - w, top),
                Pos2::new(center.x + w, top),
                Pos2::new(center.x + w, bot),
                Pos2::new(center.x, mid),
                Pos2::new(center.x - w, bot),
            ];
            painter.add(Shape::convex_polygon(
                vec![pts[0], pts[1], Pos2::new(center.x + w, mid), Pos2::new(center.x - w, mid)],
                BOOKMARK_MARKER_COLOR,
                Stroke::NONE,
            ));
            painter.add(Shape::convex_polygon(
                vec![Pos2::new(center.x - w, mid), pts[3], pts[4]],
                BOOKMARK_MARKER_COLOR,
                Stroke::NONE,
            ));
            painter.add(Shape::convex_polygon(
                vec![Pos2::new(center.x + w, mid), pts[2], pts[3]],
                BOOKMARK_MARKER_COLOR,
                Stroke::NONE,
            ));
            painter.add(Shape::closed_line(pts, edge));
        }
    }
}

fn interact_timeline_markers(
    ui: &mut Ui,
    state: &mut RewindUiState,
    clip_id: i64,
    rect: Rect,
    cy: f32,
    dur: f32,
    now_secs: f64,
    id_prefix: &str,
) -> (bool, Vec<(Pos2, rewind::library::ClipMarkerKind, bool)>) {
    let markers = state
        .snapshot
        .clips
        .iter()
        .find(|c| c.id == clip_id)
        .map(|c| c.markers.clone())
        .unwrap_or_default();
    if markers.is_empty() || dur <= 0.0 {
        return (false, Vec::new());
    }
    let mut handled = false;
    let mut remove_idx = None;
    let mut jump_to = None;
    let mut glyphs = Vec::with_capacity(markers.len());
    for (idx, marker) in markers.iter().enumerate() {
        let frac = (marker.time_secs / dur).clamp(0.0, 1.0);
        let center = Pos2::new(rect.left() + rect.width() * frac, cy);
        let hit_rect = Rect::from_center_size(center, Vec2::splat(16.0));
        let resp = ui
            .interact(hit_rect, Id::new((id_prefix, clip_id, idx)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let hovered = resp.hovered();
        if resp.clicked() {
            jump_to = Some(marker.time_secs);
            handled = true;
        } else if resp.secondary_clicked() {
            remove_idx = Some(idx);
            handled = true;
        }
        let title = format!("{} · {}", marker_display_label(marker), format_m_ss(marker.time_secs));
        tip(resp, &title, tr_ui("Click to jump · Right-click to remove"));
        glyphs.push((center, marker.kind, hovered));
    }
    if let Some(t) = jump_to {
        state.seek_to_marker(t, dur);
        ui.ctx().request_repaint();
    }
    if let Some(idx) = remove_idx {
        state.remove_clip_marker(clip_id, idx, now_secs);
        ui.ctx().request_repaint();
    }
    (handled, glyphs)
}

fn controls(ui: &mut Ui, state: &mut RewindUiState, x: egui::Rangef, cy: f32, dur: f32, now_secs: f64) {
    let play = Rect::from_center_size(Pos2::new(x.min + 10.0, cy), Vec2::splat(30.0));
    let label = tr_ui(if state.player_playing { "Pause" } else { "Play" });
    let hit = click(ui, play, Id::new("v1_play"), label, true);
    let icon = if state.player_playing { Icon::Pause } else { Icon::Play };
    ui.painter()
        .rect_filled(play, Rounding::same(8.0), hit.fill(Color32::TRANSPARENT));
    icon_at(ui, play.center(), 15.0, icon, ink());
    if hit.clicked() {
        set_playing(state, !state.player_playing);
    }
    tip(hit.resp, label, "Space");

    let speaker = Rect::from_center_size(Pos2::new(x.min + 40.0, cy), Vec2::splat(28.0));
    let muted = state.player_muted || state.player_volume <= 0.01;
    let label = tr_ui(if muted { "Unmute" } else { "Mute" });
    let hit = click(ui, speaker, Id::new("v1_player_mute"), label, true);
    icon_at(ui, speaker.center(), 17.0, if muted { Icon::SoundOff } else { Icon::SoundOn }, ink());
    if hit.clicked() {
        state.player_muted = !muted;
        if muted && state.player_volume <= 0.01 {
            state.player_volume = 0.85;
        }
    }
    tip(hit.resp, label, "");
    let rect = Rect::from_center_size(Pos2::new(x.min + 90.0, cy), Vec2::new(64.0, 12.0));
    let mut value = if muted { 0.0 } else { state.player_volume };
    if slider_at(ui, rect, Id::new("v1_player_volume"), tr_ui("Volume"), &mut value, 0.0..=1.0, 0.01, false) {
        state.player_volume = value;
        state.player_muted = value <= 0.01;
    }
    let time = format!("{} / {}", format_m_ss(state.player_pos_secs), format_m_ss(dur));
    text_left(ui, x.min + 136.0, cy, &time, label_font(), ink());

    if let Some(clip_id) = state.selected_clip_id {
        let has_bm = state.manual_bookmark_near(clip_id, state.player_pos_secs).is_some();
        let bm_rect = Rect::from_center_size(Pos2::new(x.max - 46.0, cy), Vec2::splat(30.0));
        let bm_label = tr_ui(if has_bm { "Remove Bookmark" } else { "Add Bookmark" });
        let hit = click(ui, bm_rect, Id::new("v1_bookmark"), bm_label, true);
        let bm_fill = if has_bm {
            BOOKMARK_MARKER_COLOR.gamma_multiply(0.18)
        } else {
            Color32::TRANSPARENT
        };
        ui.painter()
            .rect_filled(bm_rect, Rounding::same(8.0), hit.fill(bm_fill));
        let bm_color = if has_bm { BOOKMARK_MARKER_COLOR } else { ink() };
        icon_at(ui, bm_rect.center(), 16.0, Icon::Bookmark, bm_color);
        if hit.clicked() {
            state.toggle_player_bookmark(clip_id, state.player_pos_secs, now_secs);
        }
        tip(hit.resp, bm_label, "B");
    }

    let full = Rect::from_center_size(Pos2::new(x.max - 10.0, cy), Vec2::splat(32.0));
    let label = tr_ui(if state.modal_fullscreen { "Exit full screen" } else { "Full screen" });
    let hit = click(ui, full, Id::new("v1_fullscreen"), label, true);
    icon_at(ui, full.center(), 17.0, Icon::Fullscreen, ink());
    if hit.clicked() {
        state.modal_fullscreen = !state.modal_fullscreen;
    }
    tip(hit.resp, label, "F");
}

pub fn fullscreen_controls(
    ui: &mut Ui,
    state: &mut RewindUiState,
    area: Rect,
    dur: f32,
    alpha: f32,
    now_secs: f64,
) {
    let shown = alpha > 0.01;
    let video = Rect::from_min_max(area.min, Pos2::new(area.right(), area.bottom() - if shown { 110.0 } else { 0.0 }));
    video_click(ui, state, video);
    if !shown {
        return;
    }
    ui.scope(|ui| {
        ui.multiply_opacity(alpha);
        shade(ui, area, 0.0);
        let inner = area.shrink2(Vec2::new(24.0, 0.0));
        let bar = Rect::from_center_size(Pos2::new(area.center().x, area.bottom() - 88.0), Vec2::new(inner.width(), 14.0));
        progress(ui, state, bar, dur, now_secs);
        controls(ui, state, inner.x_range(), area.bottom() - 44.0, dur, now_secs);
    });
}

fn progress(ui: &mut Ui, state: &mut RewindUiState, rect: Rect, dur: f32, now_secs: f64) {
    let clip_id = state.selected_clip_id.unwrap_or(0);
    let resp = ui
        .interact(rect.expand2(Vec2::new(0.0, 8.0)), Id::new("v1_progress"), Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::PointingHand);
    let at = state.player_pos_secs;
    resp.widget_info(|| egui::WidgetInfo::slider(true, at as f64, tr_ui("Position")));
    let (marker_handled, marker_glyphs) =
        interact_timeline_markers(ui, state, clip_id, rect, rect.center().y, dur, now_secs, "v1_bar_m");
    let down = resp.is_pointer_button_down_on();
    if !marker_handled {
        if let Some(p) = scrub_pos(ui, &resp) {
            let t = (p.x - rect.left()) / rect.width().max(1.0) * dur;
            let start = state.trim_start_secs.clamp(0.0, dur);
            let to = t.clamp(start, state.trim_end_secs.clamp(start, dur));
            scrub(ui, state, to, p.x, Id::new(("player_scrub_drag", clip_id)), false);
        }
    }
    let x = rect.left() + rect.width() * (state.player_pos_secs / dur).clamp(0.0, 1.0);
    let track = Rect::from_center_size(rect.center(), Vec2::new(rect.width(), 4.0));
    let hover = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("hover"), resp.hovered() || down, HOVER_SECS);
    let p = ui.painter();
    p.rect_filled(track, Rounding::same(2.0), ink().gamma_multiply(0.3));
    let fill = Rect::from_min_max(track.min, Pos2::new(x, track.bottom()));
    p.rect_filled(fill, Rounding::same(2.0), accent().main);
    for &(center, kind, hovered) in &marker_glyphs {
        paint_marker_glyph(p, center, kind, hovered);
    }
    let knob = Pos2::new(x, rect.center().y);
    p.circle_filled(knob, 12.0, ink().gamma_multiply(0.16 * hover));
    p.circle_filled(knob, 7.0, ink());
    if !down && !marker_glyphs.iter().any(|&(_, _, h)| h) {
        paint_scrub_preview(ui, state, rect, dur);
    }
}

fn scrub(ui: &Ui, state: &mut RewindUiState, to: f32, pointer_x: f32, drag_flag: Id, force_drag: bool) {
    let (action, move_head) = crate::ui::plan_scrub(ui.ctx(), to, pointer_x, drag_flag, force_drag);
    if move_head {
        state.player_pos_secs = to;
    }
    crate::ui::apply_scrub_action(state.decoder.as_ref(), action);
}

fn scrub_pos(ui: &Ui, resp: &Response) -> Option<Pos2> {
    let stopped = resp.drag_stopped_by(egui::PointerButton::Primary);
    press_pos(ui, resp).or(resp.interact_pointer_pos().filter(|_| stopped))
}

fn side_panel(ui: &mut Ui, state: &mut RewindUiState, page: &Page, rect: Rect, now_secs: f64) {
    let editing = state.modal_editor_open;
    let can_edit = state.snapshot.config.clip_editor_enabled;
    let clip = page.clip;
    let mut rows = vec![("Game", clip.game.clone())];
    let count = if clip.auto_clip { 6.0 } else { 5.0 };
    let fits = 78.0 + 35.0 * count + 136.0 + SPEED_H + 16.0 + 170.0 <= rect.height();
    let compact = editing && !fits;
    let fade = mode_opacity(ui, state);
    if !compact {
        rows.push(("Created", clip_age(clip)));
        if clip.auto_clip {
            let event = clip.event_label.as_deref().map(str::trim).filter(|s| !s.is_empty());
            rows.push(("Auto Clip", event.unwrap_or(tr_ui("On")).to_owned()));
        }
    }
    rows.push(("Quality", quality(clip)));
    if !compact {
        rows.push(("Length", format_m_ss(clip.duration_secs)));
    }
    rows.push(("Size", format_file_size(clip.size_bytes)));

    let (step, first, buttons_h) = if compact { (32.0, 78.0, 88.0) } else { (35.0, 82.0, 136.0) };
    let bottom_h = match (editing, can_edit) {
        (true, _) => 170.0,
        (false, true) => 112.0,
        (false, false) => 64.0,
    };
    let markers = clip.markers.clone();
    let base_height = |n: usize| {
        let top = if n == 0 { 64.0 } else { first + step * n as f32 - 4.0 };
        (top, top + buttons_h + SPEED_H + 16.0 + bottom_h)
    };
    if compact && base_height(rows.len()).1 > rect.height() {
        rows.clear();
    }
    let (top, base_h) = base_height(rows.len());
    let free_for_markers = (rect.height() - base_h).max(0.0);
    let max_marker_rows = if free_for_markers >= 62.0 {
        ((free_for_markers - 32.0) / 30.0).floor() as usize
    } else {
        0
    };
    let markers_rows = if !compact && !markers.is_empty() {
        markers.len().div_ceil(2).min(4).min(max_marker_rows)
    } else {
        0
    };
    let markers_h = if markers_rows > 0 {
        32.0 + markers_rows as f32 * 30.0
    } else {
        0.0
    };
    let height = base_h + markers_h;

    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    if !fits {
        child.multiply_opacity(fade);
    }
    egui::ScrollArea::vertical()
        .id_salt(("v1_clip_panel", compact))
        .max_height(rect.height())
        .auto_shrink(false)
        .show(&mut child, |ui| {
            let size = Vec2::new(rect.width(), height.max(rect.height()));
            let (r, _) = ui.allocate_exact_size(size, Sense::hover());
            let title = small_title(ui, tr_ui("Details"), r.width() - 48.0);
            paint_galley(ui, r.left() + 24.0, r.top() + 37.0, title);
            let text = if compact { label_font() } else { body_font() };
            for (i, (name, value)) in rows.iter().enumerate() {
                let cy = r.top() + first + step * i as f32;
                let name = text_left(ui, r.left() + 24.0, cy, tr_ui(name), text.clone(), ink_muted());
                let room = r.right() - 24.0 - name.right() - 12.0;
                let value = fit_text_width(ui.painter(), value, text.clone(), room);
                text_right(ui, r.right() - 24.0, cy, &value, text.clone(), ink());
            }
            let slot = |y: f32| Rect::from_min_size(Pos2::new(r.left() + 24.0, y), Vec2::new(r.width() - 48.0, 40.0));
            let y = r.top() + top;
            let (look, fill) = if editing || see_through() {
                (Look::OnCard, on_card(surface_3()))
            } else {
                (Look::Secondary, surface_2())
            };
            let copy = tr_ui("Copy Video");
            if button_at(ui, slot(y), Id::new("v1_clip_copy"), look, NO_ICON, copy, true).clicked() {
                copy_video(state, page, now_secs);
            }
            let whole = state.trim_start_secs <= 0.05 && page.dur() - state.trim_end_secs <= 0.05;
            let trim = (!whole).then_some((state.trim_start_secs, state.trim_end_secs));
            panels::export_button(ui, state, clip, trim, slot(y + 48.0), fill, now_secs);
            if !compact {
                let row = slot(y + 96.0);
                let cloud = state.snapshot.config.cloud.enabled;
                if cloud {
                    let upload = if clip.cloud_local_deleted { row } else { row.with_max_x(row.right() - 48.0) };
                    let cloud_uploading = state.snapshot.cloud_uploading_clip == Some(clip.id)
                        || state.cloud.uploading_clip_id == Some(clip.id);
                    let cloud_lbl = if cloud_uploading {
                        format!("{}%", state.snapshot.cloud_upload_percent)
                    } else if clip.cloud_url.is_some() {
                        tr_ui("Copy Cloud Link").to_owned()
                    } else {
                        tr_ui("Upload & Copy Link").to_owned()
                    };
                    let icon = left_icon(Icon::Export);
                    let room = upload.width() - button_w(ui, icon, "");
                    let caption = fit_text_width(ui.painter(), &cloud_lbl, label_font(), room);
                    if button_at_with_caption(
                        ui,
                        upload,
                        Id::new(("v1_side_cloud", clip.id)),
                        look,
                        icon,
                        &cloud_lbl,
                        Some(&caption),
                        !cloud_uploading,
                    )
                    .clicked()
                    {
                        if let Some(url) = clip.cloud_url.clone() {
                            ui.ctx().copy_text(url);
                            state.status_banner = Some(("Cloud link copied".to_owned(), now_secs));
                        } else {
                            state.cloud_start_upload(clip.id, now_secs);
                        }
                    }
                }
                if !cloud || !clip.cloud_local_deleted {
                    let label = tr_ui("Show folder location");
                    let folder = if cloud { row.with_min_x(row.right() - 40.0) } else { row };
                    let hit = button_at_with_caption(
                        ui, folder, Id::new("v1_clip_folder"), look, left_icon(Icon::Folder),
                        label, (!cloud).then_some(label), true,
                    );
                    if hit.clicked() {
                        reveal_clip_with_toast(state, &clip.file_path, now_secs);
                    }
                    if cloud {
                        tip(hit.resp, label, "");
                    }
                }
            }
            speed_slider(ui, state, Rect::from_min_size(slot(y + buttons_h + 14.0).min, Vec2::new(r.width() - 48.0, 58.0)));
            if markers_h > 0.0 {
                let m_top = y + buttons_h + SPEED_H + 16.0;
                text_left(ui, r.left() + 24.0, m_top + 9.0, tr_ui("Markers"), body_font(), ink_muted());
                let avail_w = r.width() - 48.0;
                let col_w = (avail_w - 6.0) * 0.5;
                let mut jump_to = None;
                let mut remove_idx = None;
                for (idx, marker) in markers.iter().take(markers_rows * 2).enumerate() {
                    let row_i = idx / 2;
                    let col_i = idx % 2;
                    let chip = Rect::from_min_size(
                        Pos2::new(r.left() + 24.0 + col_i as f32 * (col_w + 6.0), m_top + 24.0 + row_i as f32 * 30.0),
                        Vec2::new(col_w, 24.0),
                    );
                    let label_text = marker_display_label(marker);
                    let time_text = format_m_ss(marker.time_secs);
                    let hit = click(ui, chip, Id::new(("v1_side_m", clip.id, idx)), &label_text, true);
                    ui.painter()
                        .rect_filled(chip, Rounding::same(7.0), hit.fill(on_card(surface_2())));
                    paint_marker_glyph(
                        ui.painter(),
                        Pos2::new(chip.left() + 10.0, chip.center().y),
                        marker.kind,
                        hit.hover > 0.1,
                    );
                    let time_w = text_w(ui, &time_text, micro_font());
                    text_right(ui, chip.right() - 7.0, chip.center().y, &time_text, micro_font(), ink_muted());
                    let text_room = (chip.width() - 26.0 - time_w).max(20.0);
                    text_fit(ui, chip.left() + 20.0, chip.center().y, &label_text, micro_font(), ink(), text_room);
                    if hit.clicked() {
                        jump_to = Some(marker.time_secs);
                    } else if hit.resp.secondary_clicked() {
                        remove_idx = Some(idx);
                    }
                    let tip_title = format!("{label_text} · {time_text}");
                    tip(hit.resp, &tip_title, tr_ui("Click to jump · Right-click to remove"));
                }
                if let Some(t) = jump_to {
                    state.seek_to_marker(t, page.dur());
                }
                if let Some(idx) = remove_idx {
                    state.remove_clip_marker(clip.id, idx, now_secs);
                }
            }
            let bottom = r.bottom();
            let whole_panel = ui.opacity();
            if fits {
                ui.multiply_opacity(fade);
            }
            if editing {
                let changed = edited(state, page.dur());
                let label = tr_ui("Save as Copy");
                let id = Id::new("v1_save_copy");
                if button_at(ui, slot(bottom - 170.0), id, Look::Primary, NO_ICON, label, changed).clicked() {
                    save(state, page, false, now_secs);
                }
                let label = tr_ui("Save & Replace");
                let id = Id::new("v1_save_replace");
                if button_at(ui, slot(bottom - 122.0), id, look, NO_ICON, label, changed).clicked() {
                    state.trim_replace_confirm = Some(clip.id);
                }
            } else if can_edit {
                let icon = left_icon(Icon::Edit);
                let label = tr_ui("Open in Editor");
                let id = Id::new("v1_open_editor");
                if button_at(ui, slot(bottom - 112.0), id, Look::Primary, icon, label, true).clicked() {
                    open_editor(state);
                }
            }
            ui.set_opacity(whole_panel);
            let id = Id::new(("v1_clip_delete", clip.id));
            let icon = left_icon(Icon::Trash);
            if hold_button_at(ui, slot(bottom - 64.0), id, icon, tr_ui("Delete"), on_card(surface_2())) {
                delete_clip_from_modal(ui.ctx(), state, clip.id, page.next, page.prev, now_secs);
            }
        });
}

fn speed_slider(ui: &mut Ui, state: &mut RewindUiState, rect: Rect) {
    let label = tr_ui("Speed");
    text_left(ui, rect.left(), rect.top() + 9.0, label, body_font(), ink_muted());
    text_right(ui, rect.right(), rect.top() + 9.0, &format!("{}x", state.player_speed), body_font(), ink());
    let track = Rect::from_center_size(Pos2::new(rect.center().x, rect.top() + 32.0), Vec2::new(rect.width(), 18.0));
    slider_at(ui, track, Id::new("v1_clip_speed"), label, &mut state.player_speed, 0.5..=2.0, 0.25, false);
    text_left(ui, rect.left(), rect.bottom() - 7.0, "0.5x", caption_font(), ink_muted());
    text_right(ui, rect.right(), rect.bottom() - 7.0, "2x", caption_font(), ink_muted());
}

fn copy_video(state: &mut RewindUiState, page: &Page, now_secs: f64) {
    let source = page.clip.file_path.clone();
    if !edited(state, page.dur()) {
        let message = if copy_file_to_clipboard(&source) {
            "Copied video file to clipboard"
        } else {
            "Failed to copy video to clipboard"
        };
        state.status_banner = Some((tr_ui(message).to_owned(), now_secs));
        return;
    }
    let id = page.clip.id;
    let (start_secs, end_secs) = (state.trim_start_secs, state.trim_end_secs);
    let cuts = state.edit_cut_ranges.clone();
    let mutes = state.edit_audio_mute_ranges.clone();
    let muted = state.effective_muted_tracks(page.tracks.len());
    let volumes = state.active_stem_gains_vec(page.tracks.len());
    let speed = state.saved_speed(id);
    let (tx, rx) = std::sync::mpsc::channel();
    state.copy_video_rx = Some(rx);
    state.status_banner = Some((tr_ui("Preparing the edited video for the clipboard…").to_owned(), now_secs));
    std::thread::spawn(move || {
        let dir = std::env::temp_dir();
        let mut old: Vec<_> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| {
                let name = e.file_name();
                let name = name.to_string_lossy();
                name.starts_with("rewind_copy_") && name.ends_with(".mp4")
            })
            .map(|e| (e.metadata().and_then(|m| m.modified()).ok(), e.path()))
            .collect();
        old.sort();
        old.pop();
        for (_, path) in old {
            let _ = std::fs::remove_file(path);
        }
        let target = dir.join(format!("rewind_copy_{id}_{}.mp4", rewind::win_ffi::unix_now_secs()));
        let spec = rewind::remuxer::ClipEditSpec {
            start_secs,
            end_secs,
            vertical_9_16: false,
            cut_ranges: &cuts,
            muted_audio_tracks: &muted,
            audio_mute_ranges: &mutes,
            track_volumes: &volumes,
            speed,
            cancel: None,
        };
        let result = match rewind::remuxer::edit_mp4_lossless(std::path::Path::new(&source), &target, &spec) {
            Ok(_) => {
                if copy_file_to_clipboard(&target.to_string_lossy()) {
                    Ok(())
                } else {
                    Err("Clipboard unavailable".to_owned())
                }
            }
            Err(err) => Err(err),
        };
        let _ = tx.send(result);
    });
}

#[derive(Clone, Copy)]
struct Rows {
    count: usize,
    clip_top: f32,
    clip_h: f32,
    top: f32,
    h: f32,
}

impl Rows {
    fn new(tracks: usize) -> Self {
        if refresh() {
            let h = if tracks > 1 { 30.0 } else { 36.0 };
            Self { count: tracks.max(1), clip_top: 72.0, clip_h: 44.0, top: 122.0, h }
        } else if tracks > 1 {
            Self { count: tracks, clip_top: 82.0, clip_h: 48.0, top: 136.0, h: 30.0 }
        } else {
            Self { count: 1, clip_top: 86.0, clip_h: 64.0, top: 158.0, h: 44.0 }
        }
    }

    fn content_h(&self) -> f32 {
        self.count as f32 * (self.h + 6.0) - 6.0
    }

    fn height(&self) -> f32 {
        self.top + self.content_h() + 16.0
    }
}

fn label_step(dur: f32, width: f32) -> f32 {
    const STEPS: [f32; 13] = [
        1.0, 2.0, 4.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0, 3600.0,
    ];
    STEPS
        .into_iter()
        .find(|s| s / dur * width >= 100.0)
        .unwrap_or(7200.0)
}

fn same(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() < 0.05 && (a.1 - b.1).abs() < 0.05
}

fn is_muted(ranges: &[(usize, f32, f32)], track: usize, seg: (f32, f32)) -> bool {
    ranges
        .iter()
        .any(|&(t, a, b)| t == track && a.min(b) < seg.1 - 0.05 && a.max(b) > seg.0 + 0.05)
}

fn unmute(ranges: &mut Vec<(usize, f32, f32)>, track: usize, seg: (f32, f32)) {
    let mut kept = Vec::with_capacity(ranges.len());
    for (t, a, b) in ranges.drain(..) {
        let (lo, hi) = (a.min(b), a.max(b));
        if t != track || hi <= seg.0 + 0.05 || lo >= seg.1 - 0.05 {
            kept.push((t, a, b));
            continue;
        }
        if lo + 0.05 < seg.0 {
            kept.push((t, lo, seg.0));
        }
        if hi > seg.1 + 0.05 {
            kept.push((t, seg.1, hi));
        }
    }
    *ranges = kept;
}

#[allow(clippy::too_many_arguments)]
fn timeline(
    ui: &mut Ui,
    state: &mut RewindUiState,
    page: &Page,
    area: Rect,
    rows: Rows,
    coming: f32,
    now_secs: f64,
) {
    let saved_clip = ui.clip_rect();
    ui.set_clip_rect(saved_clip.intersect(area));
    let late = |n: usize| 60.0 * coming * n as f32;
    ui.painter().rect_filled(area, Rounding::same(pick(20.0, 15.0)), board());
    let dur = page.dur();
    let inner = area.shrink2(Vec2::new(pick(20.0, 14.0), 0.0));
    let track = egui::Rangef::new(inner.left() + NAMES_W + 12.0, inner.right());
    let mut changed = tools(ui, state, page, inner);

    let ruler = Rect::from_x_y_ranges(
        track,
        area.top() + pick(58.0, 50.0)..=area.top() + rows.clip_top - pick(4.0, 3.0),
    );
    let resp = ui
        .interact(ruler.expand2(Vec2::new(0.0, 2.0)), Id::new("v1_ruler"), Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::PointingHand);
    resp.widget_info(|| egui::WidgetInfo::slider(true, state.player_pos_secs as f64, tr_ui("Position")));
    if let Some(p) = scrub_pos(ui, &resp) {
        let t = ((p.x - track.min) / track.span().max(1.0)).clamp(0.0, 1.0) * dur;
        let start = state.trim_start_secs.clamp(0.0, dur);
        let to = t.clamp(start, state.trim_end_secs.clamp(start, dur));
        scrub(ui, state, to, p.x, Id::new(("trim_scrub_drag", page.clip.id)), false);
    }
    let down = resp.is_pointer_button_down_on();
    let ruler_hover = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("hover"), resp.hovered() || down, HOVER_SECS);
    let p = ui.painter();
    p.rect_filled(ruler, Rounding::same(6.0), on_card(surface_2()));
    if ruler_hover > 0.0 {
        p.rect_filled(ruler, Rounding::same(6.0), ink().gamma_multiply(0.05 * ruler_hover));
    }
    let border = if ruler_hover > 0.1 {
        ink_muted().gamma_multiply(0.45)
    } else {
        hairline()
    };
    p.rect_stroke(ruler, Rounding::same(6.0), Stroke::new(1.0_f32, border));

    let at_track = |secs: f32| track.min + (secs / dur).clamp(0.0, 1.0) * track.span();
    let start_x = at_track(state.trim_start_secs);
    let ph_x = at_track(state.player_pos_secs);
    if ph_x > start_x {
        let prog = Rect::from_min_max(
            Pos2::new(start_x, ruler.bottom() - 2.5),
            Pos2::new(ph_x, ruler.bottom() - 0.5),
        );
        p.rect_filled(prog, Rounding::same(1.0), accent().main);
    }

    let step = label_step(dur, track.span());
    let mut t = 0.0;
    while t < dur {
        let x = track.min + t / dur * track.span();
        if x > track.max {
            break;
        }
        p.line_segment(
            [Pos2::new(x, ruler.bottom() - 5.0), Pos2::new(x, ruler.bottom() - 1.0)],
            Stroke::new(1.0_f32, ink_muted().gamma_multiply(0.55)),
        );
        if x + 38.0 <= track.max {
            text_left(ui, x + 10.0, ruler.top() + pick(8.5, 7.5), &format_m_ss(t), micro_font(), ink_muted());
        }
        let half = t + step * 0.5;
        if half < dur {
            let hx = track.min + half / dur * track.span();
            if hx < track.max - 2.0 {
                p.line_segment(
                    [Pos2::new(hx, ruler.bottom() - 3.0), Pos2::new(hx, ruler.bottom() - 1.0)],
                    Stroke::new(1.0_f32, ink_muted().gamma_multiply(0.28)),
                );
            }
        }
        t += step;
    }

    let clip_row = Rect::from_min_size(
        Pos2::new(inner.left(), area.top() + rows.clip_top),
        Vec2::new(inner.width(), rows.clip_h),
    );
    if coming <= 0.01 {
        let stem = Rect::from_min_max(
            Pos2::new(ph_x - 1.0, ruler.bottom()),
            Pos2::new(ph_x + 1.0, clip_row.top()),
        );
        p.rect_filled(stem.expand2(Vec2::new(1.0, 0.0)), Rounding::ZERO, black(0.6));
        p.rect_filled(stem, Rounding::ZERO, accent().main);
    }
    let hw = 6.0 + 1.0 * ruler_hover;
    let head = vec![
        Pos2::new(ph_x - hw, ruler.bottom() - 12.0),
        Pos2::new(ph_x + hw, ruler.bottom() - 12.0),
        Pos2::new(ph_x + hw, ruler.bottom() - 5.0),
        Pos2::new(ph_x, ruler.bottom() + 1.0),
        Pos2::new(ph_x - hw, ruler.bottom() - 5.0),
    ];
    p.add(Shape::convex_polygon(head, accent().main, Stroke::new(1.2_f32, canvas())));

    if resp.hovered() && !down {
        if let Some(hp) = ui.input(|i| i.pointer.hover_pos()) {
            let hx = hp.x.clamp(track.min, track.max);
            let ht = ((hx - track.min) / track.span().max(1.0)).clamp(0.0, 1.0) * dur;
            p.line_segment(
                [Pos2::new(hx, ruler.top() + 1.0), Pos2::new(hx, ruler.bottom() - 1.0)],
                Stroke::new(1.0_f32, ink().gamma_multiply(0.45)),
            );
            let label = format_m_ss(ht);
            let w = text_w(ui, &label, micro_font()) + 10.0;
            let cx = hx.clamp(ruler.left() + w * 0.5 + 2.0, ruler.right() - w * 0.5 - 2.0);
            let pill = Rect::from_center_size(Pos2::new(cx, ruler.center().y), Vec2::new(w, 16.0));
            p.rect_filled(pill, Rounding::same(4.0), canvas().gamma_multiply(0.92));
            p.rect_stroke(pill, Rounding::same(4.0), Stroke::new(1.0_f32, hairline()));
            p.text(pill.center(), egui::Align2::CENTER_CENTER, label, micro_font(), ink());
        }
    }

    let shift = late(1);
    let clip_track = egui::Rangef::new(track.min + shift, track.max + shift);
    clip_layer(ui, state, page, clip_row.translate(Vec2::new(shift, 0.0)), clip_track, now_secs);

    let list = Rect::from_min_max(
        Pos2::new(inner.left(), area.top() + rows.top),
        Pos2::new(inner.right(), area.bottom() - 16.0),
    );
    if page.tracks.is_empty() {
        let text = if page.audio_loading { "Loading audio tracks…" } else { "This clip has no sound" };
        text_left(ui, list.left() + 8.0, list.top() + 22.0, tr_ui(text), caption_font(), ink_muted());
    }
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(list));
    egui::ScrollArea::vertical()
        .id_salt("v1_sound_layers")
        .max_height(list.height())
        .auto_shrink(false)
        .show(&mut child, |ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::new(list.width(), rows.content_h()), Sense::hover());
            for (i, info) in page.tracks.iter().enumerate() {
                let top = r.top() + i as f32 * (rows.h + 6.0);
                let row = Rect::from_min_size(Pos2::new(r.left(), top), Vec2::new(r.width(), rows.h));
                let shift = late(i + 2);
                let track = egui::Rangef::new(track.min + shift, track.max + shift);
                changed |= sound_layer(ui, state, info, row.translate(Vec2::new(shift, 0.0)), track, dur);
            }
        });
    if changed {
        send_edits(state, page.tracks.len());
    }
    ui.set_clip_rect(saved_clip);
}

fn tools(ui: &mut Ui, state: &mut RewindUiState, page: &Page, inner: Rect) -> bool {
    let dur = page.dur();
    let top = inner.top() + pick(16.0, 12.0);
    let h = control_h();
    let mut changed = false;
    let segments = compute_timeline_segments(
        state.trim_start_secs,
        state.trim_end_secs,
        &state.edit_cut_ranges,
        &state.edit_split_points,
    );
    let at = state.player_pos_secs.clamp(0.0, dur);
    let sound = state.edit_selected_aud_seg;
    let video = state.edit_selected_vid_seg;
    let can_split = segments.iter().any(|&(s, e)| at > s + 0.15 && at < e - 0.15);
    let can_delete = video.is_some() && segments.len() > 1;
    let targets: Vec<(usize, (f32, f32))> = match (sound, video) {
        (Some((track, s, e)), _) => vec![(track, (s, e))],
        (_, Some(seg)) => page.tracks.iter().map(|t| (t.track_idx, seg)).collect(),
        _ => Vec::new(),
    };
    let muted = !targets.is_empty()
        && targets
            .iter()
            .all(|&(track, seg)| is_muted(&state.edit_audio_mute_ranges, track, seg));

    let mute = if muted { "Unmute Segment" } else { "Mute Segment" };
    let mut needed: f32 = ["Split", "Delete Segment", mute]
        .iter()
        .map(|label| button_w(ui, left_icon(Icon::Trash), tr_ui(label)) + 8.0)
        .sum();
    needed += button_w(ui, NO_ICON, tr_ui("Reset"));
    if refresh() {
        needed += button_w(ui, left_icon(Icon::Close), tr_ui("Close editor")) + 8.0;
    }
    let named = needed <= inner.width();
    let mut x = inner.left();
    let mut tool = |ui: &Ui, icon: Icon, id: &str, label: &str, hint: &str, enabled: bool| {
        let icons = left_icon(icon);
        let label = tr_ui(label);
        let w = if named { button_w(ui, icons, label) } else { h };
        let rect = Rect::from_min_size(Pos2::new(x, top), Vec2::new(w, h));
        x = rect.right() + 8.0;
        let id = Id::new(("v1_tool", id));
        let hit = if named {
            button_at(ui, rect, id, Look::OnCard, icons, label, enabled)
        } else {
            let hit = click(ui, rect, id, label, enabled);
            let dim = if enabled { 1.0 } else { 0.4 };
            let fill = hit.fill(on_card(surface_3())).gamma_multiply(dim);
            ui.painter().rect_filled(rect, Rounding::same(button_round(h)), fill);
            icon_at(ui, rect.center(), 15.0, icon, ink().gamma_multiply(dim));
            hit
        };
        let clicked = hit.clicked();
        tip(hit.resp, tr_ui(hint), "");
        clicked
    };
    if tool(ui, Icon::Scissors, "split", "Split", "Split the clip at the playhead", can_split) {
        match sound {
            Some((track, _, _)) => state.edit_audio_split_points.push((track, at)),
            None => state.edit_split_points.push(at),
        }
        state.edit_selected_aud_seg = None;
        state.edit_selected_vid_seg = None;
    }
    let hint = "Split the clip, then click the part to remove";
    let key = !ui.ctx().wants_keyboard_input() && ui.input(|i| i.key_pressed(Key::Delete));
    if tool(ui, Icon::Trash, "delete", "Delete Segment", hint, can_delete) || (key && can_delete) {
        state.edit_cut_ranges.extend(video);
        state.edit_selected_vid_seg = None;
        changed = true;
    }
    let icon = if muted { Icon::SoundOn } else { Icon::SoundOff };
    let hint = "Click a part of the clip or a sound layer first";
    if tool(ui, icon, "mute", mute, hint, !targets.is_empty()) {
        for (track, seg) in targets {
            if muted {
                unmute(&mut state.edit_audio_mute_ranges, track, seg);
            } else if !is_muted(&state.edit_audio_mute_ranges, track, seg) {
                state.edit_audio_mute_ranges.push((track, seg.0, seg.1));
            }
        }
        changed = true;
    }

    let mut right = inner.right();
    if refresh() {
        let label = tr_ui("Close editor");
        let icon = left_icon(Icon::Close);
        let w = button_w(ui, icon, label);
        let rect = Rect::from_min_size(Pos2::new(right - w, top), Vec2::new(w, h));
        right = rect.left() - 8.0;
        if button_at(ui, rect, Id::new("v1_close_editor"), Look::OnCard, icon, label, true).clicked() {
            leave(ui.ctx(), state, Leave::Player);
        }
    }
    if edited(state, dur) || has_splits(state) {
        let label = tr_ui("Reset");
        let w = button_w(ui, NO_ICON, label);
        let rect = Rect::from_min_size(Pos2::new(right - w, top), Vec2::new(w, h));
        right = rect.left() - 8.0;
        if button_at(ui, rect, Id::new("v1_reset"), Look::OnCard, NO_ICON, label, true).clicked() {
            reset_edits(state);
        }
    }
    let kept = state.export_duration_secs(page.clip, Some((state.trim_start_secs, state.trim_end_secs)));
    let range = format!(
        "{} {} {} ({kept:.1}s)",
        format_m_ss(state.trim_start_secs),
        tr_ui("to"),
        format_m_ss(state.trim_end_secs)
    );
    let room = right - x - 12.0;
    if text_w(ui, &range, label_font()) <= room {
        text_right(ui, right, top + h * 0.5, &range, label_font(), ink_muted());
    }
    changed
}

fn playhead(ui: &Ui, state: &RewindUiState, track: Rect, dur: f32) {
    let x = track.left() + (state.player_pos_secs / dur).clamp(0.0, 1.0) * track.width();
    let line = Rect::from_center_size(Pos2::new(x, track.center().y), Vec2::new(2.0, track.height()));
    let p = ui.painter();
    p.rect_filled(line.expand2(Vec2::new(1.0, 0.0)), Rounding::ZERO, black(0.6));
    p.rect_filled(line, Rounding::ZERO, accent().main);
}

fn load_filmstrip(ctx: &egui::Context, state: &mut RewindUiState, page: &Page) {
    let clip = page.clip;
    if state.filmstrip_clip != Some(clip.id) || state.filmstrip_path.as_deref() != Some(&clip.file_path) {
        state.filmstrip_clip = Some(clip.id);
        state.filmstrip_path = Some(clip.file_path.clone());
        state.filmstrip_tex.clear();
        let (tx, rx) = std::sync::mpsc::channel();
        state.filmstrip_rx = Some(rx);
        let path = clip.file_path.clone();
        let dur = page.dur();
        std::thread::spawn(move || {
            rewind::player::extract_filmstrip_stream(std::path::Path::new(&path), dur, 12, 112, |w, h, rgba| {
                tx.send((w, h, rgba)).is_ok()
            });
        });
    }
    let Some(rx) = &state.filmstrip_rx else {
        return;
    };
    loop {
        match rx.try_recv() {
            Ok((w, h, rgba)) => {
                let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                let name = format!("filmstrip_{}_{}", clip.id, state.filmstrip_tex.len());
                state
                    .filmstrip_tex
                    .push(ctx.load_texture(name, image, TextureOptions::LINEAR));
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
                return;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
        }
    }
    state.filmstrip_rx = None;
}

fn clip_layer(ui: &mut Ui, state: &mut RewindUiState, page: &Page, row: Rect, x: egui::Rangef, now_secs: f64) {
    let dur = page.dur();
    let name = Rect::from_min_size(row.min, Vec2::new(NAMES_W, row.height()));
    ui.painter().rect_filled(name, Rounding::same(8.0), on_card(surface_2()));
    let cy = row.center().y;
    icon_at(ui, Pos2::new(name.left() + 16.0, cy), 16.0, Icon::Scissors, ink_muted());
    text_left(ui, name.left() + 32.0, cy, tr_ui("Clip"), caption_font(), ink());

    load_filmstrip(ui.ctx(), state, page);
    let track = Rect::from_x_y_ranges(x, row.y_range());
    let at = |secs: f32| track.left() + (secs / dur).clamp(0.0, 1.0) * track.width();
    let tiles = (track.width() / 111.0).round().max(1.0) as usize;
    let step = (track.width() + 3.0) / tiles as f32;
    let tile_size = Vec2::new(step - 3.0, track.height());
    for i in 0..tiles {
        let tile = Rect::from_min_size(track.min + Vec2::new(step * i as f32, 0.0), tile_size);
        let loaded = state.filmstrip_tex.len();
        let at = (i * 12 + 6) / tiles;
        let Some(texture) = state.filmstrip_tex.get(at.min(loaded.saturating_sub(1))) else {
            ui.painter().rect_filled(tile, Rounding::same(4.0), surface_2());
            continue;
        };
        let [w, h] = texture.size();
        let ratio = (tile.width() / tile.height()) / (w as f32 / h.max(1) as f32);
        let uv = if ratio > 1.0 {
            Vec2::new(1.0, 1.0 / ratio)
        } else {
            Vec2::new(ratio, 1.0)
        };
        let uv = Rect::from_center_size(Pos2::new(0.5, 0.5), uv);
        picture(ui, texture.id(), tile, 4.0, uv, Color32::WHITE);
    }

    let (start, end) = (at(state.trim_start_secs), at(state.trim_end_secs));
    let segments = compute_timeline_segments(
        state.trim_start_secs,
        state.trim_end_secs,
        &state.edit_cut_ranges,
        &state.edit_split_points,
    );
    let selected = state.edit_selected_vid_seg;
    for (i, &seg) in segments.iter().enumerate() {
        let rect = Rect::from_x_y_ranges(at(seg.0)..=at(seg.1), track.y_range());
        let label = format!("{} {} {}", format_m_ss(seg.0), tr_ui("to"), format_m_ss(seg.1));
        let hit_min_x = if i == 0 {
            (rect.left() + HANDLE_W + 4.0).min(rect.right())
        } else {
            rect.left()
        };
        let hit_max_x = if i + 1 == segments.len() {
            (rect.right() - HANDLE_W - 4.0).max(hit_min_x)
        } else {
            rect.right()
        };
        let hit_rect = Rect::from_x_y_ranges(hit_min_x..=hit_max_x, track.y_range());
        let resp = ui
            .interact(hit_rect, Id::new(("v1_clip_part", i)), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::PointingHand);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &label));
        let hover = ui
            .ctx()
            .animate_bool_with_time(resp.id.with("hover"), resp.hovered(), HOVER_SECS);
        let chosen = selected.is_some_and(|s| same(s, seg));
        let light = if chosen { pick(0.28, 0.12) } else { 0.08 * hover };
        if segments.len() > 1 {
            ui.painter()
                .rect_filled(rect, Rounding::same(6.0), ink().gamma_multiply(light));
        }
        let whole = segments.len() == 1;
        let dragged = resp.dragged_by(egui::PointerButton::Primary)
            || resp.drag_stopped_by(egui::PointerButton::Primary);
        let pointer = if whole {
            scrub_pos(ui, &resp)
        } else {
            resp.interact_pointer_pos().filter(|_| dragged)
        };
        if let Some(p) = pointer {
            let t = ((p.x - track.left()) / track.width().max(1.0)).clamp(0.0, 1.0) * dur;
            let start_t = state.trim_start_secs.clamp(0.0, dur);
            let to = t.clamp(start_t, state.trim_end_secs.clamp(start_t, dur));
            scrub(ui, state, to, p.x, Id::new(("trim_scrub_drag", page.clip.id)), !whole);
        }
        if resp.clicked() {
            state.edit_selected_vid_seg = (whole || !chosen).then_some(seg);
            state.edit_selected_aud_seg = None;
        }
    }
    let p = ui.painter();
    for &(a, b) in &state.edit_cut_ranges {
        let cut = Rect::from_x_y_ranges(at(a.min(b))..=at(a.max(b)), track.y_range());
        p.rect_filled(cut, Rounding::ZERO, board());
    }
    let outside = canvas().gamma_multiply(0.78);
    p.rect_filled(
        Rect::from_x_y_ranges(track.left()..=start + HANDLE_W * 0.5, track.y_range()),
        Rounding::ZERO,
        outside,
    );
    p.rect_filled(
        Rect::from_x_y_ranges(end - HANDLE_W * 0.5..=track.right(), track.y_range()),
        Rounding::ZERO,
        outside,
    );
    let frame = Rect::from_x_y_ranges(start..=end, track.y_range());
    if !refresh() {
        p.rect_stroke(frame.shrink(1.5), Rounding::same(8.5), Stroke::new(3.0_f32, ink()));
    }
    for pair in segments.windows(2) {
        let split = Rect::from_x_y_ranges(at(pair[0].1) - 2.0..=at(pair[1].0) + 2.0, track.y_range());
        p.rect_filled(split, Rounding::ZERO, board());
    }
    if refresh() {
        for &(a, b) in &state.edit_cut_ranges {
            let cut = Rect::from_x_y_ranges(at(a.min(b)) + 2.0..=at(a.max(b)) - 2.0, track.y_range());
            p.rect_filled(cut, Rounding::same(8.0), surface_1());
            let text = tr_ui("{} removed").replace("{}", &format!("{:.1}s", (b - a).abs()));
            let w = text_w(ui, &text, micro_font()) + 20.0;
            if cut.width() > w + 12.0 {
                let left = cut.center().x - w * 0.5;
                icon_at(ui, Pos2::new(left + 6.0, cy), 12.0, Icon::Trash, ink_muted());
                text_left(ui, left + 20.0, cy, &text, micro_font(), ink_muted());
            }
        }
    }
    if let Some(seg) = selected.filter(|&s| segments.len() > 1 && segments.iter().any(|&o| same(o, s))) {
        let part = Rect::from_x_y_ranges(at(seg.0) + 2.0..=at(seg.1) - 2.0, track.y_range());
        let (width, color) = pick((3.0, ink()), (2.0, accent().main));
        p.rect_stroke(part.shrink(width * 0.5), Rounding::same(6.0), Stroke::new(width, color));
    }
    if refresh() {
        for &(a, b) in &segments {
            let text = format!("{:.1}s", b - a);
            let w = text_w(ui, &text, micro_font()) + 12.0;
            let left = at(a) + if a <= state.trim_start_secs { HANDLE_W + 5.0 } else { 7.0 };
            if left + w + HANDLE_W < at(b) {
                let chip = Rect::from_center_size(Pos2::new(left + w * 0.5, cy), Vec2::new(w, 19.0));
                p.rect_filled(chip, Rounding::same(6.0), black(0.75));
                text_left(ui, left + 6.0, cy, &text, micro_font(), ink());
            }
        }
    }
    playhead(ui, state, track, dur);
    let (_, filmstrip_markers) = interact_timeline_markers(
        ui,
        state,
        page.clip.id,
        track,
        track.top() + 8.0,
        dur,
        now_secs,
        "v1_film_m",
    );
    for &(center, kind, hovered) in &filmstrip_markers {
        paint_marker_glyph(ui.painter(), center, kind, hovered);
    }

    for is_start in [true, false] {
        let handle = if is_start {
            Rect::from_min_size(frame.min, Vec2::new(HANDLE_W, frame.height()))
        } else {
            Rect::from_min_max(Pos2::new(frame.right() - HANDLE_W, frame.top()), frame.max)
        };
        let (l, r) = if is_start { (10.0, 0.0) } else { (0.0, 10.0) };
        let round = Rounding {
            nw: l,
            sw: l,
            ne: r,
            se: r,
        };
        ui.painter().rect_filled(handle, round, ink());
        ui.painter().rect_filled(
            Rect::from_center_size(handle.center(), Vec2::new(2.0, 16.0)),
            Rounding::same(1.0),
            ink_muted(),
        );
        let id = Id::new(("v1_trim", is_start));
        let resp = ui
            .interact(handle.expand2(Vec2::new(4.0, 0.0)), id, Sense::drag())
            .on_hover_cursor(CursorIcon::ResizeHorizontal);
        let secs = if is_start { state.trim_start_secs } else { state.trim_end_secs };
        let label = tr_ui(if is_start { "Start" } else { "End" });
        resp.widget_info(|| egui::WidgetInfo::slider(true, secs as f64, label));
        let held = resp.dragged_by(egui::PointerButton::Primary)
            || resp.drag_stopped_by(egui::PointerButton::Primary);
        if let (true, Some(p)) = (held, resp.interact_pointer_pos()) {
            let grip = id.with("grip");
            if resp.drag_started_by(egui::PointerButton::Primary) {
                ui.data_mut(|d| d.insert_temp(grip, p.x - at(secs)));
            }
            let x = p.x - ui.data(|d| d.get_temp::<f32>(grip)).unwrap_or(0.0);
            let raw = ((x - track.left()) / track.width()).clamp(0.0, 1.0) * dur;
            let to = if is_start {
                let to = raw.min((state.trim_end_secs - 0.2).max(0.0));
                state.trim_start_secs = to;
                to
            } else {
                let to = raw.max((state.trim_start_secs + 0.2).min(dur));
                state.trim_end_secs = to;
                to
            };
            state.edit_selected_vid_seg = None;
            state.edit_selected_aud_seg = None;
            scrub(ui, state, to, p.x, Id::new(("trim_scrub_drag", page.clip.id)), true);
        }
    }
}

fn sound_layer(ui: &mut Ui, state: &mut RewindUiState, info: &AudioTrackInfo, row: Rect, x: egui::Rangef, dur: f32) -> bool {
    let track_idx = info.track_idx;
    let mut changed = false;
    let muted = state.edit_muted_tracks.contains(&track_idx);
    let solo = state.edit_solo_track == Some(track_idx);
    let silent = muted || (state.edit_solo_track.is_some() && !solo);
    let cy = row.center().y;
    let box_h = if row.height() > 40.0 { 32.0 } else { 28.0 };
    let names = Rect::from_center_size(Pos2::new(row.left() + NAMES_W * 0.5, cy), Vec2::new(NAMES_W, box_h));
    ui.painter().rect_filled(names, Rounding::same(8.0), on_card(surface_2()));
    let small = |dx: f32| Rect::from_center_size(Pos2::new(names.left() + dx, cy), Vec2::splat(24.0));

    let label = tr_ui(if muted { "Unmute" } else { "Mute" });
    let hit = click(ui, small(16.0), Id::new(("v1_layer_mute", track_idx)), label, true);
    ui.painter()
        .rect_filled(small(16.0), Rounding::same(6.0), hit.fill(on_card(surface_3())));
    let (icon, color) = if muted { (Icon::SoundOff, danger()) } else { (Icon::SoundOn, ink()) };
    icon_at(ui, small(16.0).center(), 14.0, icon, color);
    if hit.clicked() {
        if muted {
            state.edit_muted_tracks.retain(|t| *t != track_idx);
        } else {
            state.edit_muted_tracks.push(track_idx);
        }
        changed = true;
    }
    tip(hit.resp, label, "");

    let label = tr_ui("Solo");
    let hit = click(ui, small(46.0), Id::new(("v1_layer_solo", track_idx)), label, true);
    let (fill, color) = if solo {
        (hit.fill_button(accent().button), accent().on_button)
    } else {
        (hit.fill(on_card(surface_3())), hit.muted_to_ink())
    };
    ui.painter().rect_filled(small(46.0), Rounding::same(6.0), fill);
    ui.painter()
        .text(small(46.0).center(), egui::Align2::CENTER_CENTER, "S", micro_font(), color);
    if hit.clicked() {
        state.edit_solo_track = (!solo).then_some(track_idx);
        changed = true;
    }
    tip(hit.resp, label, tr_ui("Hear only this layer"));

    let color = if silent { ink_muted() } else { ink() };
    let name = text_fit(ui, names.left() + 64.0, cy, tr_ui(&info.label), caption_font(), color, 80.0);
    let hit = ui.interact(name, Id::new(("v1_layer_name", track_idx)), Sense::hover());
    tip(hit, tr_ui(&info.label), "");
    let volume = Rect::from_center_size(Pos2::new(names.right() - 30.0, cy), Vec2::new(44.0, 12.0));
    let mut pct = state.edit_track_volumes.get(&track_idx).copied().unwrap_or(1.0) * 100.0;
    let id = Id::new(("v1_layer_volume", track_idx));
    if slider_at(ui, volume, id, tr_ui("Volume"), &mut pct, 0.0..=150.0, 5.0, silent) {
        if pct == 100.0 {
            state.edit_track_volumes.remove(&track_idx);
        } else {
            state.edit_track_volumes.insert(track_idx, pct / 100.0);
        }
        changed = true;
    }

    let track = Rect::from_x_y_ranges(x, row.y_range());
    ui.painter().rect_filled(track, Rounding::same(8.0), canvas());
    let at = |secs: f32| track.left() + (secs / dur).clamp(0.0, 1.0) * track.width();
    let mut splits = state.edit_split_points.clone();
    let own = state.edit_audio_split_points.iter().filter(|(t, _)| *t == track_idx);
    splits.extend(own.map(|(_, at)| *at));
    let segments = compute_timeline_segments(
        state.trim_start_secs,
        state.trim_end_secs,
        &state.edit_cut_ranges,
        &splits,
    );
    let heard: Vec<(f32, f32)> = segments
        .iter()
        .copied()
        .filter(|seg| !silent && !is_muted(&state.edit_audio_mute_ranges, track_idx, *seg))
        .collect();
    for (i, &seg) in segments.iter().enumerate() {
        let rect = Rect::from_x_y_ranges(at(seg.0)..=at(seg.1), track.y_range());
        let label = format!(
            "{} {} {} {}",
            tr_ui(&info.label),
            format_m_ss(seg.0),
            tr_ui("to"),
            format_m_ss(seg.1)
        );
        let hit = click(ui, rect, Id::new(("v1_sound_part", track_idx, i)), &label, true);
        let chosen = state
            .edit_selected_aud_seg
            .is_some_and(|(t, a, b)| t == track_idx && same((a, b), seg));
        let light = if chosen { 0.28 } else { 0.06 * hit.hover };
        ui.painter()
            .rect_filled(rect, Rounding::same(6.0), ink().gamma_multiply(light));
        if hit.clicked() {
            state.edit_selected_aud_seg = (!chosen).then_some((track_idx, seg.0, seg.1));
            state.edit_selected_vid_seg = None;
        }
    }
    let bars = (track.width() / 8.87).round().max(1.0) as usize;
    let step = track.width() / bars as f32;
    let tallest = track.height() * 0.76;
    let p = ui.painter();
    for i in 0..bars {
        let share = |n: usize| n * info.peaks.len() / bars;
        let from = share(i).min(info.peaks.len());
        let to = share(i + 1).max(from + 1).min(info.peaks.len());
        let peak = info.peaks[from..to].iter().copied().fold(0.0, f32::max);
        let secs = (i as f32 + 0.5) / bars as f32 * dur;
        let on = heard.iter().any(|&(a, b)| secs >= a && secs <= b);
        let center = Pos2::new(track.left() + step * (i as f32 + 0.5), track.center().y);
        let bar = Rect::from_center_size(center, Vec2::new(4.0, (peak * tallest).clamp(4.0, tallest)));
        p.rect_filled(bar, Rounding::same(1.5), if on { ink_muted() } else { surface_3() });
    }
    for pair in segments.windows(2) {
        let split = Rect::from_x_y_ranges(at(pair[0].1) - 2.0..=at(pair[1].0) + 2.0, track.y_range());
        p.rect_filled(split, Rounding::ZERO, board());
    }
    playhead(ui, state, track, dur);
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unmuting_a_part_keeps_the_mute_around_it() {
        let mut ranges = vec![(0, 0.0, 10.0), (1, 0.0, 10.0)];
        unmute(&mut ranges, 0, (4.0, 6.0));
        assert_eq!(ranges, vec![(0, 0.0, 4.0), (0, 6.0, 10.0), (1, 0.0, 10.0)]);
        assert!(!is_muted(&ranges, 0, (4.0, 6.0)));
        assert!(is_muted(&ranges, 0, (0.0, 4.0)));
    }

    #[test]
    fn timeline_sizes_and_labels_match_the_design() {
        assert_eq!(Rows::new(1).height(), 218.0);
        assert_eq!(Rows::new(5).height(), 326.0);
        assert_eq!(label_step(28.0, 1108.0), 4.0);
    }

    #[test]
    fn dragging_reaches_the_spot_where_the_pointer_stops() {
        let ctx = egui::Context::default();
        let mut state = RewindUiState::for_tests();
        for (time, x, to) in [(1.00, 10.0, 5.0), (1.02, 24.0, 6.0), (1.10, 24.0, 6.0)] {
            let input = egui::RawInput {
                time: Some(time),
                events: vec![egui::Event::PointerButton {
                    pos: Pos2::new(x, 10.0),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            };
            let _ = ctx.run(input, |c| {
                egui::CentralPanel::default().show(c, |ui| {
                    scrub(ui, &mut state, to, x, Id::new("spot"), false);
                });
            });
        }
        assert!((state.player_pos_secs - 6.0).abs() < 1e-4);
        assert_eq!(
            crate::ui::plan_scrub(&ctx, 6.0, 24.0, Id::new("spot"), false),
            (crate::ui::ScrubAction::None, true)
        );
    }

    fn click_from_to(from: Pos2, to: Pos2) -> bool {
        let ctx = egui::Context::default();
        let panel = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
        let card = panel.shrink(40.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut left = false;
        for events in [
            vec![],
            vec![egui::Event::PointerMoved(from), button(from, true)],
            vec![egui::Event::PointerMoved(to)],
            vec![button(to, false)],
            vec![],
        ] {
            let input = egui::RawInput { events, screen_rect: Some(panel), ..Default::default() };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    left |= clicked_outside(ui, panel, card);
                });
            });
        }
        left
    }

    #[test]
    fn up_next_cards_match_the_design() {
        let size = next_card_size(98.0);
        assert_eq!(size, Vec2::new(150.0, 78.0));
        assert_eq!(whole_cards(740.0, size.x), 4);
        assert_eq!(whole_cards(60.0, size.x), 1);
    }

    fn nine_clips() -> Vec<ClipRecord> {
        (1..=9)
        .map(|id| ClipRecord {
            id,
            file_path: format!("C:/missing/{id}.mp4"),
            thumb_path: String::new(),
            title: format!("Clip {id}"),
            game: "Valorant".to_owned(),
            duration_secs: 12.0,
            width: 1920,
            height: 1080,
            fps: 60,
            codec: "HEVC".to_owned(),
            size_bytes: 1,
            created_at_unix: 100 - id,
            favorite: false,
            collection: None,
            auto_clip: false,
            event_label: None,
            markers: Vec::new(),
            ..Default::default()
        })
        .collect()
    }

    #[test]
    fn escape_in_the_title_only_cancels_the_rename() {
        let ctx = egui::Context::default();
        crate::setup_fonts(&ctx);
        let mut state = RewindUiState::for_tests();
        state.snapshot.clips = nine_clips();
        state.selected_clip_id = Some(1);
        state.trim_end_secs = 12.0;
        let mut time = 10.0;
        let mut send = |state: &mut RewindUiState, events: Vec<egui::Event>| {
            for events in [events, vec![], vec![]] {
                time += 1.0 / 60.0;
                let input = egui::RawInput {
                    time: Some(time),
                    events,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
                    ..Default::default()
                };
                let _ = ctx.run(input, |ctx| crate::ui::render_clip_modal(ctx, state, time));
            }
        };
        let escape = || {
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        };
        send(&mut state, vec![]);
        start_rename(&mut state, &nine_clips()[0]);
        send(&mut state, vec![]);
        send(&mut state, vec![egui::Event::Text(" x".to_owned())]);
        assert_eq!(state.rename_buf, "Clip 1 x");
        send(&mut state, escape());
        assert_eq!((state.rename_editing, state.selected_clip_id), (false, Some(1)));
        send(&mut state, escape());
        assert_eq!(state.selected_clip_id, None, "the next Esc closes the page");
    }

    #[test]
    fn clicks_on_the_clip_page_land() {
        let ctx = egui::Context::default();
        crate::setup_fonts(&ctx);
        let mut state = RewindUiState::for_tests();
        state.snapshot.clips = nine_clips();
        state.selected_clip_id = Some(1);
        state.trim_end_secs = 12.0;
        let body = Rect::from_min_max(Pos2::new(40.0, 88.0), Pos2::new(1240.0, 772.0));
        let left = body.with_max_x(body.right() - PANEL_W - GAP);
        let mut time = 10.0;
        let mut click_at = |state: &mut RewindUiState, at: Pos2| {
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let mut events = vec![vec![], vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false)]];
            events.resize_with(40, Vec::new);
            for events in events {
                time += 1.0 / 60.0;
                let input = egui::RawInput {
                    time: Some(time),
                    events,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
                    ..Default::default()
                };
                let _ = ctx.run(input, |ctx| {
                    let open = state.selected_clip_id;
                    let clip = state.snapshot.clips.iter().find(|c| Some(c.id) == open).unwrap().clone();
                    let page = Page {
                        clip: &clip,
                        prev: None,
                        next: None,
                        loading: false,
                        audio_loading: false,
                        thumb: None,
                        tracks: &[],
                    };
                    egui::CentralPanel::default().show(ctx, |ui| {
                        header(ui, state, &page, left, time);
                        stage(ui, state, &page, body, left, time);
                    });
                });
            }
        };
        let first = |ctx: &egui::Context| ctx.data(|d| d.get_temp::<Shown>(Id::new("v1_up_next"))).unwrap().first;
        let third = Pos2::new(left.left() + NEXT_NAMES_W + 400.0, body.bottom() - 40.0);
        let arrow = Pos2::new(left.left() + 60.0, body.bottom() - 25.0);
        click_at(&mut state, left.min + Vec2::new(70.0, 20.0));
        assert!(state.rename_editing, "the title opens for typing");
        assert_eq!(state.rename_buf, "Clip 1");
        click_at(&mut state, Pos2::new(5.0, 5.0));
        assert!(!state.rename_editing);
        click_at(&mut state, arrow);
        assert_eq!((first(&ctx), state.selected_clip_id), (4, Some(1)));
        click_at(&mut state, third);
        assert_eq!(state.selected_clip_id, Some(7));
        state.modal_editor_open = true;
        click_at(&mut state, Pos2::new(5.0, 5.0));
        click_at(&mut state, third);
        assert_eq!(state.selected_clip_id, Some(7), "the editor is open");
    }

    #[test]
    fn up_next_scrolls_smoothly_and_player_wheel_steps_volume_by_five_percent() {
        let ctx = egui::Context::default();
        crate::setup_fonts(&ctx);
        let mut state = RewindUiState::for_tests();
        state.snapshot.clips = nine_clips();
        state.selected_clip_id = Some(1);
        state.player_volume = 0.85;
        state.player_muted = false;
        let body = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 760.0));
        let left = body.with_max_x(body.right() - PANEL_W - GAP);
        let mut time = 1.0;
        let run = |state: &mut RewindUiState, time: &mut f64, events: Vec<egui::Event>| {
            *time += 0.016;
            let clip = state
                .snapshot
                .clips
                .iter()
                .find(|c| Some(c.id) == state.selected_clip_id)
                .unwrap()
                .clone();
            let page = Page {
                clip: &clip,
                prev: None,
                next: None,
                loading: false,
                audio_loading: false,
                thumb: None,
                tracks: &[],
            };
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(body),
                    time: Some(*time),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        header(ui, state, &page, left, *time);
                        stage(ui, state, &page, body, left, *time);
                    });
                },
            )
        };

        let strip_pos = Pos2::new(left.left() + NEXT_NAMES_W + 200.0, body.bottom() - 40.0);
        let video_pos = Pos2::new(left.center().x, body.top() + HEADER_H + 140.0);
        for _ in 0..3 {
            run(&mut state, &mut time, vec![egui::Event::PointerMoved(strip_pos)]);
        }
        let wheel = |pos: Pos2, dx: f32, dy: f32| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: Vec2::new(dx, dy),
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        run(&mut state, &mut time, wheel(strip_pos, 0.0, -1.0));
        let s1 = ctx.data(|d| d.get_temp::<Shown>(Id::new("v1_up_next"))).unwrap();
        assert!(s1.target > 0.0, "wheel down on Up Next should advance target right");
        assert!(s1.scroll.at < s1.target, "Up Next scroll should glide smoothly instead of snapping");
        assert!((state.player_volume - 0.85).abs() < 0.001, "Up Next wheel must not touch volume");
        for _ in 0..25 {
            run(&mut state, &mut time, vec![egui::Event::PointerMoved(strip_pos)]);
        }
        let s2 = ctx.data(|d| d.get_temp::<Shown>(Id::new("v1_up_next"))).unwrap();
        assert!((s2.scroll.at - s2.target).abs() < 2.0, "Up Next spring should settle near target");

        run(&mut state, &mut time, wheel(strip_pos, 0.0, 4.0));
        let s3 = ctx.data(|d| d.get_temp::<Shown>(Id::new("v1_up_next"))).unwrap();
        assert_eq!(s3.target, 0.0, "wheel up on Up Next should scroll back left to 0");

        state.selected_clip_id = Some(5);
        run(&mut state, &mut time, vec![egui::Event::PointerMoved(strip_pos)]);
        let sw1 = ctx.data(|d| d.get_temp::<Shown>(Id::new("v1_up_next"))).unwrap();
        assert!(sw1.target > 100.0 && sw1.scroll.at < sw1.target, "clip switch should glide smoothly");
        for _ in 0..30 {
            run(&mut state, &mut time, vec![egui::Event::PointerMoved(strip_pos)]);
        }
        let sw2 = ctx.data(|d| d.get_temp::<Shown>(Id::new("v1_up_next"))).unwrap();
        assert!((sw2.scroll.at - sw2.target).abs() < 2.0, "clip switch spring should settle");

        let strip_before = sw2.target;
        run(&mut state, &mut time, wheel(video_pos, 0.0, 1.0));
        assert!((state.player_volume - 0.90).abs() < 0.001, "Line 1.0 adds +5%");
        assert!(!state.player_muted);
        assert_eq!(
            ctx.data(|d| d.get_temp::<Shown>(Id::new("v1_up_next"))).unwrap().target,
            strip_before,
            "player wheel must not scroll Up Next"
        );

        state.player_volume = 0.50;
        for _ in 0..8 {
            run(&mut state, &mut time, wheel(video_pos, 0.0, 0.125));
        }
        assert!((state.player_volume - 0.55).abs() < 0.001, "8x Line 0.125 adds +5% total");

        run(&mut state, &mut time, wheel(video_pos, 0.0, 2.0));
        assert!((state.player_volume - 0.65).abs() < 0.001, "Line 2.0 adds +10%");

        for _ in 0..8 {
            run(&mut state, &mut time, wheel(video_pos, 0.0, 1.0));
        }
        assert!((state.player_volume - 1.0).abs() < 0.001, "volume clamps at 100%");

        state.player_volume = 0.05;
        run(&mut state, &mut time, wheel(video_pos, 0.0, -1.0));
        assert_eq!(state.player_volume, 0.0);
        assert!(state.player_muted, "stepping down to 0% mutes player");

        run(&mut state, &mut time, wheel(video_pos, 0.0, 1.0));
        assert!((state.player_volume - 0.05).abs() < 0.001, "scrolling up from muted restores 5%");
        assert!(!state.player_muted);
    }

    #[test]
    fn the_speed_slider_changes_what_the_editor_saves() {
        let ctx = egui::Context::default();
        crate::setup_fonts(&ctx);
        let mut state = RewindUiState::for_tests();
        state.snapshot.clips = nine_clips();
        state.selected_clip_id = Some(1);
        state.trim_end_secs = 12.0;
        let clip = nine_clips().remove(0);
        let rect = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(232.0, 58.0));
        let press = |state: &mut RewindUiState, x: f32| {
            let at = Pos2::new(x, rect.top() + 32.0);
            for pressed in [None, Some(true), Some(false)] {
                let mut events = vec![egui::Event::PointerMoved(at)];
                events.extend(pressed.map(|pressed| egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }));
                let input = egui::RawInput { events, ..Default::default() };
                let _ = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| speed_slider(ui, state, rect));
                });
            }
        };
        press(&mut state, rect.right() - 2.0);
        assert_eq!(state.player_speed, 2.0);
        assert!(!edited(&state, 12.0), "watching faster is no edit");
        assert_eq!((state.saved_speed(1), state.export_duration_secs(&clip, None)), (1.0, 12.0));
        open_editor(&mut state);
        assert_eq!(state.player_speed, 1.0, "the editor starts at normal speed");
        press(&mut state, rect.left() + 2.0);
        assert!(edited(&state, 12.0));
        assert_eq!((state.saved_speed(1), state.saved_speed(2)), (0.5, 1.0));
        assert_eq!(state.export_duration_secs(&clip, None), 24.0);
        reset_edits(&mut state);
        assert_eq!((state.player_speed, edited(&state, 12.0)), (1.0, false));
    }

    #[test]
    fn controls_leave_when_a_playing_clip_is_left_alone() {
        let ctx = egui::Context::default();
        let mut state = RewindUiState::for_tests();
        let video = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 450.0));
        let mut time = 10.0;
        let mut shown = |state: &RewindUiState, secs: f64, mouse: Option<Pos2>| {
            let mut alpha = 0.0;
            for n in 0..(secs * 60.0) as usize {
                time += 1.0 / 60.0;
                let at = mouse.filter(|_| n < 2).map(|p| p + Vec2::splat(n as f32 * 3.0));
                let input = egui::RawInput {
                    time: Some(time),
                    events: at.map(egui::Event::PointerMoved).into_iter().collect(),
                    ..Default::default()
                };
                let _ = ctx.run(input, |ctx| {
                    egui::CentralPanel::default()
                        .show(ctx, |ui| alpha = controls_alpha(ui, state, video, time));
                });
            }
            alpha
        };
        state.player_playing = true;
        assert_eq!(shown(&state, 1.5, Some(Pos2::new(400.0, 100.0))), 1.0);
        assert_eq!(shown(&state, 1.5, None), 0.0);
        assert_eq!(shown(&state, 0.5, Some(Pos2::new(300.0, 120.0))), 1.0);
        assert_eq!(shown(&state, 4.0, Some(Pos2::new(300.0, 420.0))), 1.0, "mouse rests on the controls");
        assert_eq!(shown(&state, 4.0, Some(Pos2::new(300.0, 100.0))), 0.0);
        state.player_playing = false;
        assert_eq!(shown(&state, 4.0, None), 1.0, "paused");
    }

    #[test]
    fn only_a_click_around_the_card_leaves_the_clip() {
        let (around, inside) = (Pos2::new(20.0, 150.0), Pos2::new(200.0, 150.0));
        assert!(click_from_to(around, around));
        assert!(!click_from_to(inside, inside));
        assert!(!click_from_to(inside, around));
        assert!(!click_from_to(around, inside));
    }

    #[test]
    fn editor_scrub_works_from_video_bar_ruler_and_filmstrip() {
        for theme in [UiTheme::Rewind, UiTheme::RewindRefresh] {
            UI_THEME.with(|t| t.set(theme));
            let ctx = egui::Context::default();
            crate::setup_fonts(&ctx);
            let mut state = RewindUiState::for_tests();
            state.snapshot.config.clip_editor_enabled = true;
            state.snapshot.clips = nine_clips();
            state.selected_clip_id = Some(1);
            state.modal_editor_open = true;
            state.player_playing = false;
            state.player_pos_secs = 2.0;
            state.trim_start_secs = 0.0;
            state.trim_end_secs = 12.0;
            let size = Vec2::new(1280.0, 800.0);
            let mut time = 10.0;
            let mut run = |state: &mut RewindUiState, frames: usize, first: Vec<egui::Event>| {
                let mut last = None;
                for i in 0..frames {
                    time += 1.0 / 60.0;
                    let input = egui::RawInput {
                        time: Some(time),
                        events: if i == 0 { first.clone() } else { Vec::new() },
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                        ..Default::default()
                    };
                    last = Some(ctx.run(input, |c| crate::ui::render_clip_modal(c, state, time)));
                }
                last.unwrap()
            };
            let _ = run(&mut state, 40, Vec::new());

            let prog_rect = ctx.memory(|m| m.area_rect(Id::new("v1_clip_page"))).unwrap();
            assert!(prog_rect.width() > 900.0);
            let bar_r = ctx
                .read_response(Id::new("v1_progress"))
                .expect("video progress bar stays visible in editor")
                .rect;
            let ruler_r = ctx
                .read_response(Id::new("v1_ruler"))
                .expect("editor ruler present")
                .rect;
            let seg_r = ctx
                .read_response(Id::new(("v1_clip_part", 0_usize)))
                .expect("filmstrip segment present")
                .rect;

            let btn = |pos: Pos2, button: egui::PointerButton, pressed: bool| egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };

            let bar_mid = Pos2::new(bar_r.left() + bar_r.width() * 0.5, bar_r.center().y);
            let _ = run(&mut state, 1, vec![egui::Event::PointerMoved(bar_mid), btn(bar_mid, egui::PointerButton::Primary, true)]);
            let _ = run(&mut state, 2, vec![btn(bar_mid, egui::PointerButton::Primary, false)]);
            assert!(
                (state.player_pos_secs - 6.0).abs() < 0.6,
                "{theme:?} video bar click moved playhead to {}",
                state.player_pos_secs
            );

            let ruler_q3 = Pos2::new(ruler_r.left() + ruler_r.width() * 0.75, ruler_r.center().y);
            let _ = run(&mut state, 1, vec![egui::Event::PointerMoved(ruler_q3), btn(ruler_q3, egui::PointerButton::Primary, true)]);
            let _ = run(&mut state, 2, vec![btn(ruler_q3, egui::PointerButton::Primary, false)]);
            assert!(
                (state.player_pos_secs - 9.0).abs() < 0.6,
                "{theme:?} ruler click moved playhead to {}",
                state.player_pos_secs
            );

            let seg_q1 = Pos2::new(seg_r.left() + seg_r.width() * 0.25, seg_r.center().y);
            let _ = run(&mut state, 1, vec![egui::Event::PointerMoved(seg_q1), btn(seg_q1, egui::PointerButton::Primary, true)]);
            let _ = run(&mut state, 2, vec![btn(seg_q1, egui::PointerButton::Primary, false)]);
            assert!(
                (state.player_pos_secs - 3.0).abs() < 1.0,
                "{theme:?} unsplit filmstrip click moved playhead to {}",
                state.player_pos_secs
            );

            let drag_from = seg_q1;
            let drag_to = Pos2::new(seg_r.left() + seg_r.width() * 0.7, seg_r.center().y);
            let _ = run(&mut state, 1, vec![egui::Event::PointerMoved(drag_from), btn(drag_from, egui::PointerButton::Primary, true)]);
            let _ = run(&mut state, 3, vec![egui::Event::PointerMoved(drag_to)]);
            let _ = run(&mut state, 2, vec![btn(drag_to, egui::PointerButton::Primary, false)]);
            assert!(
                (state.player_pos_secs - 8.4).abs() < 1.0,
                "{theme:?} filmstrip drag moved playhead to {}",
                state.player_pos_secs
            );

            let saved_pos = state.player_pos_secs;
            let _ = run(&mut state, 1, vec![egui::Event::PointerMoved(drag_from), btn(drag_from, egui::PointerButton::Secondary, true)]);
            let _ = run(&mut state, 3, vec![egui::Event::PointerMoved(drag_to)]);
            let _ = run(&mut state, 2, vec![btn(drag_to, egui::PointerButton::Secondary, false)]);
            assert!(
                (state.player_pos_secs - saved_pos).abs() < 1e-4,
                "{theme:?} right-button drag on filmstrip moved playhead"
            );

            state.edit_split_points.push(6.0);
            state.edit_selected_vid_seg = None;
            state.player_pos_secs = 9.0;
            let _ = run(&mut state, 3, Vec::new());
            let left_seg = ctx
                .read_response(Id::new(("v1_clip_part", 0_usize)))
                .expect("first split segment")
                .rect;
            let left_mid = left_seg.center();
            let _ = run(&mut state, 1, vec![egui::Event::PointerMoved(left_mid), btn(left_mid, egui::PointerButton::Primary, true)]);
            let _ = run(&mut state, 2, vec![btn(left_mid, egui::PointerButton::Primary, false)]);
            assert_eq!(state.edit_selected_vid_seg, Some((0.0, 6.0)), "{theme:?} split click selects segment");
            assert!(
                (state.player_pos_secs - 9.0).abs() < 1e-4,
                "{theme:?} split click moved playhead to {}",
                state.player_pos_secs
            );

            while state.filmstrip_rx.is_some() {
                std::thread::sleep(std::time::Duration::from_millis(5));
                let _ = run(&mut state, 1, Vec::new());
            }
            let _ = run(&mut state, 40, Vec::new());
            let out = run(&mut state, 1, Vec::new());
            let delay = out
                .viewport_output
                .get(&egui::ViewportId::ROOT)
                .map(|v| v.repaint_delay)
                .unwrap_or(std::time::Duration::MAX);
            assert!(delay >= std::time::Duration::from_secs(60), "{theme:?} paused editor spun: {delay:?}");
        }
    }

    #[test]
    fn filmstrip_seeks_on_press_and_trim_handles_move_only_as_far_as_the_pointer() {
        use egui::PointerButton::{Primary, Secondary};
        for theme in [UiTheme::Rewind, UiTheme::RewindRefresh] {
            for size in [Vec2::new(960.0, 600.0), Vec2::new(1280.0, 800.0)] {
                UI_THEME.with(|t| t.set(theme));
                let ctx = egui::Context::default();
                crate::setup_fonts(&ctx);
                let mut state = RewindUiState::for_tests();
                state.snapshot.clips = nine_clips();
                state.selected_clip_id = Some(1);
                state.modal_editor_open = true;
                state.trim_end_secs = 12.0;
                let mut time = 10.0;
                let mut run = |state: &mut RewindUiState, wait: f64, events: Vec<egui::Event>| {
                    time += wait;
                    let input = egui::RawInput {
                        time: Some(time),
                        events,
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                        ..Default::default()
                    };
                    let _ = ctx.run(input, |c| crate::ui::render_clip_modal(c, state, time));
                };
                let moved = egui::Event::PointerMoved;
                let btn = |pos, button, pressed| egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                for _ in 0..60 {
                    run(&mut state, 0.02, Vec::new());
                }
                let rect = |id: Id| ctx.read_response(id).expect("widget present").rect;
                let ruler = rect(Id::new("v1_ruler"));
                let film = rect(Id::new(("v1_clip_part", 0_usize)));
                let x = |secs: f32| ruler.left() + ruler.width() * secs / 12.0;

                let at = Pos2::new(x(5.0), film.center().y);
                run(&mut state, 0.02, vec![moved(at)]);
                run(&mut state, 0.02, vec![btn(at, Primary, true)]);
                assert!((state.player_pos_secs - 5.0).abs() < 0.01, "{theme:?} {size:?} no seek on press");
                run(&mut state, 1.5, vec![btn(at, Primary, false)]);
                assert!((state.player_pos_secs - 5.0).abs() < 0.01, "{theme:?} {size:?} long press lost");

                for (start, from_secs, to_secs) in [(true, 0.0, 3.0), (false, 12.0, 9.0)] {
                    let from = rect(Id::new(("v1_trim", start))).center();
                    let to = from + Vec2::new(x(to_secs) - x(from_secs), 0.0);
                    let edge = |s: &RewindUiState| if start { s.trim_start_secs } else { s.trim_end_secs };
                    run(&mut state, 0.02, vec![moved(from)]);
                    for button in [Primary, Secondary] {
                        run(&mut state, 0.02, vec![btn(from, button, true)]);
                        run(&mut state, 0.05, vec![btn(from, button, false)]);
                        let got = edge(&state);
                        assert!((got - from_secs).abs() < 0.001, "{theme:?} {size:?} {button:?} click cut to {got}");
                    }
                    run(&mut state, 0.02, vec![btn(from, Primary, true)]);
                    run(&mut state, 0.02, vec![moved(from.lerp(to, 0.8))]);
                    run(&mut state, 0.02, vec![moved(to), btn(to, Primary, false)]);
                    let got = edge(&state);
                    assert!((got - to_secs).abs() < 0.01, "{theme:?} {size:?} drag ended at {got}");
                    run(&mut state, 0.5, Vec::new());
                }
            }
        }
    }
}
