use super::*;

const CARDS_H: f32 = 260.0;
const CARD_H: f32 = 120.0;

pub fn render(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64) {
    page(ui, library_scroll(state), |ui| {
        page_title(ui, tr_ui("Clips & Highlights"));
        ui.add_space(24.0);
        section_title(ui, tr_ui("Your games"));
        ui.add_space(14.0);
        let (row, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), CARDS_H), Sense::hover());
        let cols = library::columns(row.width());
        let col = (row.width() - GAP * (cols - 1) as f32) / cols as f32;
        let recorder = Rect::from_min_max(Pos2::new(row.right() - col, row.top()), row.max);
        recorder_column(ui, state, recorder, now_secs);
        let area = Rect::from_min_max(row.min, Pos2::new(recorder.left() - GAP, row.bottom()));
        if area.width() > 100.0 && state.snapshot_loaded {
            games(ui, state, area, col, now_secs);
        }

        ui.add_space(24.0);
        let title = section_title(ui, tr_ui("Recent Captures"));
        if !state.snapshot_loaded {
            return;
        }
        if state.snapshot.clips.is_empty() {
            ui.add_space(24.0);
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 280.0), Sense::hover());
            no_clips(ui, state, rect);
            return;
        }
        let all = text_link(
            ui,
            title.right(),
            title.center().y,
            Id::new("v1_all_clips"),
            tr_ui("See all clips"),
        );
        if all.clicked() {
            state.filter_pill = FilterPill::AllClips;
            state.navigate(NavTab::AllClips);
        }
        ui.add_space(24.0);
        let mut clips: Vec<&ClipRecord> = state.snapshot.clips.iter().collect();
        clips.sort_by_key(|c| std::cmp::Reverse((c.created_at_unix, c.id)));
        let clips: Vec<ClipRecord> = clips.into_iter().take(cols * 2).cloned().collect();
        library::clip_grid(ui, state, &clips, now_secs, "home");
    });
}

pub fn render_refresh(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64) {
    page(ui, library_scroll(state), |ui| {
        section_title(ui, tr_ui("Your games"));
        ui.add_space(12.0);
        let cols = library::columns(ui.available_width());
        let col = (ui.available_width() - gap() * (cols - 1) as f32) / cols as f32;
        let height = (col - 10.0) * 9.0 / 16.0 + 57.0;
        let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
        if !state.snapshot_loaded {
            return;
        }
        let games = ordered_games(state);
        if games.is_empty() {
            no_games(ui, state, row);
        }
        let shown = if games.len() > cols { cols - 1 } else { games.len() };
        let slot = |i: usize| {
            let left = row.left() + i as f32 * (col + gap());
            Rect::from_min_size(Pos2::new(left, row.top()), Vec2::new(col, height))
        };
        for (i, game) in games[..shown].iter().enumerate() {
            picture_card(ui, state, slot(i), game, now_secs);
        }
        if shown < games.len() {
            more_games(ui, state, slot(shown), &games[shown..]);
        }
        ui.add_space(16.0);
        library::filters(ui, state);
        ui.add_space(14.0);
        library::clips(ui, state, now_secs, "home");
    });
}

fn picture_card(ui: &mut Ui, state: &mut RewindUiState, rect: Rect, game: &GameDeckSummary, now_secs: f64) {
    let id = Id::new(("v1_game", &game.name));
    let filter = FilterPill::Game(game.name.clone());
    let selected = state.filter_pill == filter;
    let hit = click(ui, rect, id, &game.name, true);
    hit.resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, &game.name)
    });
    let menu = id.with("cover");
    let over = ui.rect_contains_pointer(rect) || hit.resp.has_focus() || popup_open(ui.ctx(), menu);
    let show = ui
        .ctx()
        .animate_bool_with_time(id.with("controls"), over, HOVER_SECS);
    ui.painter()
        .rect_filled(rect, Rounding::same(17.0), hit.fill(glass(surface_1())));
    let art_rect = Rect::from_min_max(rect.min + Vec2::splat(5.0), Pos2::new(rect.right() - 5.0, rect.bottom() - 52.0));
    ui.painter()
        .rect_filled(art_rect, Rounding::same(12.0), surface_2());
    let art = game_art(ui, state, game);
    let tint = loaded(ui, id, art.is_some());
    if let Some(tex) = art {
        let uv = medal_cover_uv(tex.size_vec2(), art_rect.size());
        picture(ui, tex.id(), art_rect, 12.0, uv, tint);
    }
    let ring = ui
        .ctx()
        .animate_bool_with_time(id.with("selected"), selected, HOVER_SECS);
    if ring > 0.0 {
        let edge = Stroke::new(2.0_f32, accent().main.gamma_multiply(ring));
        ui.painter()
            .rect_stroke(rect.shrink(1.0), Rounding::same(16.0), edge);
    }
    let count = game.clip_count.to_string();
    let w = (text_w(ui, &count, micro_font()) + 14.0).max(22.0);
    let badge = Rect::from_min_size(
        Pos2::new(art_rect.right() - 8.0 - w, art_rect.top() + 8.0),
        Vec2::new(w, 22.0),
    );
    ui.painter()
        .rect_filled(badge, Rounding::same(11.0), black(0.75));
    ui.painter()
        .text(badge.center(), egui::Align2::CENTER_CENTER, count, micro_font(), ink());

    let cy = rect.bottom() - 26.0;
    let icon = Rect::from_min_size(Pos2::new(rect.left() + 13.0, cy - 14.0), Vec2::splat(28.0));
    game_icon(ui, state, icon, &game.name, 8.0);
    let x = icon.right() + 10.0;
    let room = rect.right() - 12.0 - x;
    text_fit(ui, x, cy - 8.5, &game.name, font(13.5, Weight::SemiBold), ink(), room);
    let stats = if game.clip_count == 0 {
        tr_ui("No clips yet").to_owned()
    } else {
        let age = RewindUiState::format_relative_unix(game.latest_unix);
        format!("{} • {}", library::clip_count(game.clip_count), translated_age(&age))
    };
    text_fit(ui, x, cy + 9.0, &stats, caption_font(), ink_muted(), room);

    let mut used = false;
    if show > 0.01 {
        let center = art_rect.min + Vec2::splat(21.0);
        let label = tr_ui("Change cover");
        let pen = library::round_button(ui, center, id.with("pen"), Icon::Edit, label, show);
        if pen.clicked() {
            set_popup(ui.ctx(), menu, true);
            used = true;
        }
        tip(pen.resp, label, tr_ui("16:9 works best"));
    }
    if hit.clicked() && !used {
        library::set_filter(state, if selected { FilterPill::AllClips } else { filter });
    }
    if hit.resp.secondary_clicked() {
        set_popup(ui.ctx(), menu, true);
    }
    let anchor = Rect::from_min_size(art_rect.min + Vec2::splat(6.0), Vec2::splat(30.0));
    let done = popup(ui.ctx(), menu, anchor, 236.0, false, false, |ui| {
        cover_menu(ui, state, &game.name, now_secs)
    });
    if done == Some(true) {
        set_popup(ui.ctx(), menu, false);
    }
}

fn section_title(ui: &mut Ui, text: &str) -> Rect {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::hover());
    let title = small_title(ui, text, rect.width());
    paint_galley(ui, rect.left(), rect.center().y, title);
    rect
}

pub fn no_clips(ui: &Ui, state: &RewindUiState, rect: Rect) {
    let keys = key_labels(&state.snapshot.config.hotkey_save_clip);
    let length = match state.snapshot.config.clip_length {
        rewind::config::ClipLength::Min1 => tr_ui("minute"),
        other => tr_ui(other.settings_label()),
    };
    let (title, text) = match state.snapshot.active_game.as_deref() {
        Some(game) if state.snapshot.replay_on => (
            tr_ui("{} is ready, now go play").replace("{}", game),
            tr_ui("Rewind is recording. Press this after a good moment to save the last {}"),
        ),
        _ => (
            tr_ui("Your first clip will show up here").to_owned(),
            tr_ui("While you play, press this to save the last {}"),
        ),
    };
    library::empty(ui, rect, Icon::Scissors, &title, &text.replace("{}", length));
    if let Some(k)=crate::ui::pad::hint(ui,"Save Clip") {
        k.paint(ui,rect.center()+Vec2::new(0.0,54.0));
        return;
    }
    let w = keycaps_w(ui, &keys, true);
    keycaps(ui, rect.center().x - w * 0.5, rect.center().y + 54.0, &keys, true);
}

fn ordered_games(state: &RewindUiState) -> Vec<GameDeckSummary> {
    let mut games = state.dynamic_games();
    if let Some(name) = &state.snapshot.active_game {
        if !games.iter().any(|g| g.name.eq_ignore_ascii_case(name)) {
            games.push(GameDeckSummary {
                name: name.clone(),
                clip_count: 0,
                total_bytes: 0,
                latest_unix: 0,
                latest_thumb_path: String::new(),
            });
        }
    }
    games.sort_by_key(|g| std::cmp::Reverse(g.clip_count));
    if let Some(at) = games.iter().position(|g| g.name.eq_ignore_ascii_case("Imported")) {
        let imported = games.remove(at);
        games.insert(at.max(games.len().min(5)), imported);
    }
    games
}

fn split_rows(count: usize) -> [usize; 2] {
    [count.div_ceil(2), count / 2]
}

fn games(ui: &mut Ui, state: &mut RewindUiState, area: Rect, col: f32, now_secs: f64) {
    let games = ordered_games(state);
    if games.is_empty() {
        no_games(ui, state, area);
        return;
    }
    let side = |left: f32| Rect::from_min_max(Pos2::new(left, area.top()), area.max);
    let room = area.width() - col - GAP;
    if room < 160.0 {
        game_card(ui, state, area, &games[0], true, now_secs);
        return;
    }
    let first_w = if games.len() <= 3 { room } else { col };
    let first = Rect::from_min_size(area.min, Vec2::new(first_w, CARDS_H));
    game_card(ui, state, first, &games[0], true, now_secs);
    let rest = side(first.right() + GAP);
    match games.len() {
        1 => {
            dashed_box(ui, rest, 20.0);
            let c = rest.center();
            icon_at(ui, Pos2::new(c.x, c.y - 34.0), 24.0, Icon::Games, ink_muted());
            let title = small_title(ui, tr_ui("Your next game"), rest.width() - 32.0);
            paint_galley(ui, c.x - title.size().x * 0.5, c.y + 7.0, title);
            let text = tr_ui("Open it and it shows up here");
            let text = fit_text_width(ui.painter(), text, label_font(), rest.width() - 32.0);
            let w = text_w(ui, &text, label_font());
            text_left(ui, c.x - w * 0.5, c.y + 36.0, &text, label_font(), ink_muted());
        }
        2 => game_card(ui, state, rest, &games[1], false, now_secs),
        _ => {
            let per_row = ((rest.width() + GAP) / 200.0).floor().clamp(1.0, 3.0) as usize;
            let others = &games[1..];
            let fits = per_row * 2;
            let (shown, more) = if others.len() > fits {
                others.split_at(fits - 1)
            } else {
                (others, &others[..0])
            };
            let slots = shown.len() + usize::from(!more.is_empty());
            let mut slot = 0;
            for (row, count) in split_rows(slots).into_iter().enumerate() {
                let w = (rest.width() - GAP * (count.max(1) - 1) as f32) / count.max(1) as f32;
                for i in 0..count {
                    let rect = Rect::from_min_size(
                        Pos2::new(
                            rest.left() + i as f32 * (w + GAP),
                            rest.top() + row as f32 * (CARD_H + GAP),
                        ),
                        Vec2::new(w, CARD_H),
                    );
                    match shown.get(slot) {
                        Some(game) => game_card(ui, state, rect, game, false, now_secs),
                        None => more_games(ui, state, rect, more),
                    }
                    slot += 1;
                }
            }
        }
    }
}

fn no_games(ui: &mut Ui, state: &mut RewindUiState, area: Rect) {
    dashed_box(ui, area, 20.0);
    let c = area.center();
    icon_at(ui, Pos2::new(c.x, c.y - 62.0), 26.0, Icon::Games, ink_muted());
    let title = small_title(ui, tr_ui("No games yet"), area.width() - 32.0);
    paint_galley(ui, c.x - title.size().x * 0.5, c.y - 19.0, title);
    let text = tr_ui("Open a game and Rewind finds it by itself. It will show up here.");
    let text = fit_text_width(ui.painter(), text, body_font(), area.width() - 32.0);
    let w = text_w(ui, &text, body_font());
    text_left(ui, c.x - w * 0.5, c.y + 10.0, &text, body_font(), ink_muted());
    let (add, import) = (tr_ui("Add a game"), tr_ui("Import clips"));
    let (add_w, import_w) = (button_w(ui, NO_ICON, add), button_w(ui, NO_ICON, import));
    let left = Pos2::new(c.x - (add_w + import_w + 10.0) * 0.5, c.y + 35.0);
    let rect = Rect::from_min_size(left, Vec2::new(add_w, 40.0));
    if button_at(ui, rect, Id::new("v1_add_game"), Look::Primary, NO_ICON, add, true).clicked() {
        panels::open_settings(ui.ctx(), state, SettingsCategory::Games);
    }
    let rect = Rect::from_min_size(
        Pos2::new(rect.right() + 10.0, left.y),
        Vec2::new(import_w, 40.0),
    );
    if button_at(ui, rect, Id::new("v1_import"), Look::OnCard, NO_ICON, import, true).clicked() {
        settings::start_import(state);
    }
}

fn band(ctx: &egui::Context, name: &'static str, base: Color32, top: Color32) -> TextureHandle {
    painted(ctx, Id::new(("v1_band", name)), [210, 120], |x, y| {
        let edge = 0.62 - 0.33 * y;
        let t = ((edge - x) * 210.0 + 0.5).clamp(0.0, 1.0);
        lerp_color(base, lerp_color(top, base, y), t)
    })
}

fn game_art(ui: &Ui, state: &mut RewindUiState, game: &GameDeckSummary) -> Option<TextureHandle> {
    let ctx = ui.ctx();
    let cfg = &state.snapshot.config;
    let hidden = cfg
        .hidden_game_covers
        .iter()
        .any(|g| g.eq_ignore_ascii_case(&game.name));
    let custom = cfg
        .custom_game_covers
        .get(&game.name)
        .filter(|p| std::path::Path::new(p.as_str()).is_file())
        .cloned();
    if let (false, Some(path)) = (hidden, custom) {
        return state.get_or_load_thumbnail(ctx, &path);
    }
    if game.name.eq_ignore_ascii_case("Desktop") {
        let (base, top) = (Color32::from_rgb(0x1E, 0x1F, 0x22), Color32::from_rgb(0x4A, 0x4D, 0x57));
        return Some(band(ctx, "desktop", base, top));
    }
    if game.name.eq_ignore_ascii_case("Imported") {
        let (base, top) = (Color32::from_rgb(0x24, 0x13, 0x1A), Color32::from_rgb(0x8E, 0x31, 0x4B));
        return Some(band(ctx, "imported", base, top));
    }
    let cover = if hidden {
        None
    } else {
        state.get_or_fetch_game_cover(ctx, &game.name)
    };
    cover.or_else(|| state.get_or_load_thumbnail(ctx, &game.latest_thumb_path))
}

fn game_card(
    ui: &mut Ui,
    state: &mut RewindUiState,
    rect: Rect,
    game: &GameDeckSummary,
    first: bool,
    now_secs: f64,
) {
    let hit = click(ui, rect, Id::new(("v1_game", &game.name)), &game.name, true);
    let round = Rounding::same(20.0);
    ui.painter().rect_filled(rect, round, surface_2());
    let art = game_art(ui, state, game);
    let tint = loaded(ui, hit.resp.id, art.is_some());
    if let Some(tex) = art {
        let uv = medal_cover_uv(tex.size_vec2(), rect.size());
        picture(ui, tex.id(), rect, 20.0, uv, tint);
    }
    let shade = painted(ui.ctx(), Id::new("v1_card_shade"), [1, 64], |_, y| {
        black(0.15 + 0.7 * ((y - 0.25) / 0.75).clamp(0.0, 1.0))
    });
    let full = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    picture(ui, shade.id(), rect, 20.0, full, Color32::WHITE);
    ui.painter()
        .rect_filled(rect, round, hit.fill(Color32::TRANSPARENT));

    let (pad, icon, name_y, stats_y) = if first {
        (20.0, 40.0, 60.0, 30.0)
    } else {
        (16.0, 32.0, 51.0, 26.0)
    };
    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.left() + pad + icon * 0.5, rect.bottom() - (name_y + stats_y) * 0.5 - 3.0),
        Vec2::splat(icon),
    );
    game_icon(ui, state, icon_rect, &game.name, icon * 0.25);
    let x = icon_rect.right() + 12.0;
    let w = rect.right() - pad - x;
    let name = if first {
        title_galley(ui, &game.name, 32.0, -0.03, Weight::SemiBold, w)
    } else {
        small_title(ui, &game.name, w)
    };
    paint_galley(ui, x, rect.bottom() - name_y, name);
    let stats = if game.clip_count == 0 {
        tr_ui("No clips yet").to_owned()
    } else {
        format!("{} · {}", library::clip_count(game.clip_count), library::size_text(game.total_bytes))
    };
    text_fit(
        ui,
        x,
        rect.bottom() - stats_y,
        &stats,
        label_font(),
        Color32::from_gray(0xD0),
        w,
    );
    if hit.clicked() {
        state.filter_pill = FilterPill::Game(game.name.clone());
        state.navigate(NavTab::AllClips);
    }
    hit.resp.context_menu(|ui| {
        cover_menu(ui, state, &game.name, now_secs);
    });
}

fn cover_menu(ui: &mut Ui, state: &mut RewindUiState, game: &str, now_secs: f64) -> bool {
    ui.set_min_width(210.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    let id = Id::new(("v1_cover", game));
    let hidden = state
        .snapshot
        .config
        .hidden_game_covers
        .iter()
        .any(|g| g.eq_ignore_ascii_case(game));
    let has_key = !state.snapshot.config.steamgriddb_api_key.trim().is_empty();
    let mut changed = false;
    let mut picked = false;
    if menu_pick(ui, id.with("set"), tr_ui("Choose cover picture"), false) {
        picked = true;
        if let Some(chosen) = pick_image_file_dialog() {
            state.thumb_cache.remove(&chosen);
            let cfg = &mut state.snapshot.config;
            cfg.custom_game_covers.insert(game.to_owned(), chosen);
            cfg.hidden_game_covers.retain(|g| !g.eq_ignore_ascii_case(game));
            changed = true;
        }
        ui.close_menu();
    }
    if has_key && menu_pick(ui, id.with("refresh"), tr_ui("Refresh SteamGridDB Cover"), false) {
        let _ = std::fs::remove_file(rewind::game_icons::cover_cache_path_for_game(game));
        state.game_cover_cache.remove(game);
        let cfg = &mut state.snapshot.config;
        cfg.hidden_game_covers.retain(|g| !g.eq_ignore_ascii_case(game));
        cfg.custom_game_covers.remove(game);
        changed = true;
        ui.close_menu();
    }
    if !hidden && menu_pick(ui, id.with("clip"), tr_ui("Use latest clip as cover"), false) {
        let cfg = &mut state.snapshot.config;
        cfg.custom_game_covers.remove(game);
        cfg.hidden_game_covers.push(game.to_owned());
        changed = true;
        ui.close_menu();
    }
    if changed {
        state.push_config_update(now_secs);
    }
    picked || changed
}

fn more_games(ui: &mut Ui, state: &mut RewindUiState, rect: Rect, games: &[GameDeckSummary]) {
    let id = Id::new("v1_more_games");
    let label = format!("{} {}", games.len(), tr_ui("more games"));
    let hit = click(ui, rect, id, &label, true);
    let open = popup_open(ui.ctx(), id);
    let fill = if open { glass(surface_3()) } else { hit.fill(glass(surface_1())) };
    ui.painter()
        .rect_filled(rect, Rounding::same(pick(20.0, 17.0)), fill);
    for (i, game) in games.iter().take(4).enumerate() {
        let icon = Rect::from_min_size(
            rect.min + Vec2::new(16.0 + 38.0 * i as f32, 16.0),
            Vec2::splat(32.0),
        );
        if icon.right() <= rect.right() - 12.0 {
            game_icon(ui, state, icon, &game.name, 9.0);
        }
    }
    let x = rect.left() + 16.0;
    let w = rect.width() - 56.0;
    let title = title_galley(ui, &label, 18.0, 0.0, Weight::SemiBold, w);
    paint_galley(ui, x, rect.top() + 73.0, title);
    let clips = games.iter().map(|g| g.clip_count).sum();
    let bytes = games.iter().map(|g| g.total_bytes).sum();
    let stats = format!("{} · {}", library::clip_count(clips), library::size_text(bytes));
    text_fit(ui, x, rect.top() + 95.0, &stats, caption_font(), ink_muted(), w);
    chevron(ui, Pos2::new(rect.right() - 22.5, rect.top() + 83.0), id);
    if hit.clicked() {
        set_popup(ui.ctx(), id, !open);
    }
    if let Some(game) = library::more_games_menu(ui.ctx(), state, id, rect, games) {
        library::set_filter(state, FilterPill::Game(game));
        if !refresh() {
            state.navigate(NavTab::AllClips);
        }
    }
}

fn recorder_column(ui: &mut Ui, state: &mut RewindUiState, area: Rect, now_secs: f64) {
    let card = Rect::from_min_size(area.min, Vec2::new(area.width(), CARD_H));
    let id = Id::new("v1_recorder_card");
    let status = panels::recorder_status(state);
    let color = status
        .game
        .as_ref()
        .map(|g| state.game_icon_colors.get(g).copied().unwrap_or(surface_3()));
    if let Some(color) = color {
        let tex = painted(ui.ctx(), Id::new(("v1_recorder_tint", color)), [64, 24], |x, y| {
            let t = (0.35 + 0.65 * x - 0.55 * y).clamp(0.0, 1.0);
            lerp_color(surface_1(), color, t * 0.85)
        });
        let full = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        picture(ui, tex.id(), card, 20.0, full, glass(Color32::WHITE));
    } else {
        ui.painter().rect_filled(card, Rounding::same(20.0), glass(surface_1()));
    }
    let muted = if color.is_some() { ink() } else { ink_muted() };
    let icon = Rect::from_min_size(card.min + Vec2::splat(16.0), Vec2::splat(40.0));
    match &status.game {
        Some(game) => game_icon(ui, state, icon, game, 10.0),
        None => {
            ui.painter().rect_filled(icon, Rounding::same(10.0), on_card(surface_3()));
            icon_at(ui, icon.center(), 20.0, Icon::Games, ink());
        }
    }
    let x = icon.right() + 12.0;
    let w = card.right() - 72.0 - x;
    text_fit(ui, x, card.top() + 27.0, &status.title, body_font(), ink(), w);
    let detail_x = if status.dot == ink_muted() {
        x
    } else {
        ui.painter()
            .circle_filled(Pos2::new(x + 3.5, card.top() + 46.5), 3.5, status.dot);
        x + 13.0
    };
    text_fit(ui, detail_x, card.top() + 46.5, &status.detail, caption_font(), muted, w - 13.0);
    let on = state.snapshot.replay_on;
    let switch = |right: f32, cy: f32| {
        Rect::from_center_size(Pos2::new(right - 22.0, cy), Vec2::new(44.0, 26.0))
    };
    let rect = switch(card.right() - 16.0, icon.center().y);
    if toggle_at(ui, rect, id.with("on"), tr_ui("Record with Rewind"), on, true) {
        state.dispatch_ipc(IpcRequest::SetReplay(!on), now_secs);
    }

    let cy = card.top() + 88.0;
    text_left(ui, card.left() + 16.0, cy, tr_ui("Clip length"), label_font(), muted);
    let label = tr_ui(state.snapshot.config.clip_length.settings_label());
    let w = text_w(ui, label, label_font()) + 41.0;
    let pick = Rect::from_min_size(
        Pos2::new(card.right() - 16.0 - w, cy - 16.0),
        Vec2::new(w, 32.0),
    );
    let length_id = id.with("length");
    let hit = click(ui, pick, length_id, tr_ui("Clip length"), true);
    let open = popup_open(ui.ctx(), length_id);
    let base = if color.is_some() {
        Color32::from_rgba_premultiplied(51, 51, 51, 51)
    } else {
        on_card(surface_3())
    };
    let fill = if open { over(base, open_fill(), 1.0) } else { hit.fill(base) };
    ui.painter().rect_filled(pick, Rounding::same(16.0), fill);
    text_left(ui, pick.left() + 12.0, cy, label, label_font(), ink());
    chevron(ui, Pos2::new(pick.right() - 16.5, cy), length_id);
    if hit.clicked() {
        set_popup(ui.ctx(), length_id, !open);
    }
    panels::clip_length_menu(ui.ctx(), state, length_id, pick, now_secs);

    let tile_w = (area.width() - GAP) * 0.5;
    let auto = state.snapshot.config.auto_clip.enabled;
    let mic = state.snapshot.config.mic_enabled;
    let mic_icon = if mic { Icon::Mic } else { Icon::MicOff };
    for (i, (icon, name, on)) in [
        (Icon::AutoClipping, "Auto Clip", auto),
        (mic_icon, "Microphone", mic),
    ]
    .into_iter()
    .enumerate()
    {
        let tile = Rect::from_min_size(
            Pos2::new(area.left() + i as f32 * (tile_w + GAP), area.top() + CARD_H + GAP),
            Vec2::new(tile_w, CARD_H),
        );
        let round = Rounding::same(20.0);
        if on {
            ui.painter().rect_filled(tile, round, glass(surface_1()));
        } else {
            let edge = Stroke::new(1.0_f32, hairline());
            ui.painter().rect(tile.shrink(0.5), round, glass(canvas()), edge);
        }
        let color = if on { ink() } else { ink_muted() };
        icon_at(ui, tile.min + Vec2::new(26.0, 29.0), 20.0, icon, color);
        let rect = switch(tile.right() - 16.0, tile.top() + 29.0);
        if toggle_at(ui, rect, id.with(name), tr_ui(name), on, true) {
            if i == 0 {
                state.dispatch_ipc(IpcRequest::SetAutoClipEnabled(!on), now_secs);
            } else {
                state.snapshot.config.mic_enabled = !on;
                state.dispatch_ipc(IpcRequest::SetMicEnabled(!on), now_secs);
            }
        }
        let cy = tile.bottom() - 26.0;
        let word = tr_ui(if on { "On" } else { "Off" });
        let mut room = tile.width() - 32.0;
        let left_over = room - text_w(ui, word, label_font()) - 8.0;
        if text_w(ui, tr_ui(name), body_font()) <= left_over {
            text_right(ui, tile.right() - 16.0, cy, word, label_font(), ink_muted());
            room = left_over;
        }
        text_fit(ui, tile.left() + 16.0, cy, tr_ui(name), body_font(), color, room);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_small_cards_split_three_and_two() {
        assert_eq!(split_rows(2), [1, 1]);
        assert_eq!(split_rows(5), [3, 2]);
        assert_eq!(split_rows(6), [3, 3]);
    }
}
