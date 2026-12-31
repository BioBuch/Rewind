use super::*;

pub fn picture_round() -> f32 {
    pick(16.0, 12.0)
}

pub fn columns(width: f32) -> usize {
    ((width + gap()) / 345.0).round().max(1.0) as usize
}

pub fn render(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64) {
    page(ui, library_scroll(state), |ui| {
        let favorites = state.active_tab == NavTab::Favorites;
        let title = pick("Your Library", "All Clips");
        page_title(ui, tr_ui(if favorites { "Favorites" } else { title }));
        if refresh() && state.snapshot_loaded {
            let clips = state.snapshot.clips.iter();
            let clips: Vec<u64> = clips
                .filter(|c| !favorites || c.favorite)
                .map(|c| c.size_bytes)
                .collect();
            let size = size_text(clips.iter().sum());
            let stats = format!("{} • {size} {}", clip_count(clips.len()), tr_ui("stored"));
            let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), Sense::hover());
            text_left(ui, row.left(), row.center().y, &stats, label_font(), ink_muted());
        }
        ui.add_space(pick(24.0, 14.0));
        filters(ui, state);
        if state.snapshot.all_clips_missing_count == 0 {
            state.missing_clips_prompt_dismissed = false;
        }
        if state.snapshot.all_clips_missing_count > 0 && !state.missing_clips_prompt_dismissed {
            ui.add_space(12.0);
            egui::Frame::none()
                .fill(surface_1())
                .stroke(Stroke::new(1.0_f32, surface_3()))
                .rounding(Rounding::same(12.0))
                .inner_margin(Margin::symmetric(14.0, 10.0))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let msg = format!(
                            "{} ({}) — {}",
                            tr_ui("All clips are missing from your clips folder"),
                            state.snapshot.all_clips_missing_count,
                            tr_ui("Includes favorites; cloud-only clips are kept."),
                        );
                        ui.label(RichText::new(msg).font(label_font()).color(ink()));
                        if button(ui, Look::OnCardDanger, left_icon(Icon::Trash), tr_ui("Remove missing clips")).clicked() {
                            state.dispatch_ipc(IpcRequest::PruneMissingClips, now_secs);
                            state.missing_clips_prompt_dismissed = true;
                        }
                        if button(ui, Look::Plain, NO_ICON, tr_ui("Dismiss")).clicked() {
                            state.missing_clips_prompt_dismissed = true;
                        }
                    });
                });
        }
        ui.add_space(pick(24.0, 14.0));
        clips(ui, state, now_secs, "library");
    });
}

pub fn clips(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64, salt: &'static str) {
    let favorites = state.active_tab == NavTab::Favorites;
    if !state.snapshot_loaded {
        return;
    }
    let clips = state.filtered_clips_arc();
    if let FilterPill::Game(game) = state.filter_pill.clone() {
        if salt != "home" {
            game_header(ui, state, &game, &clips, now_secs);
        }
    }
    if !clips.is_empty() {
        clip_grid(ui, state, &clips, now_secs, salt);
        return;
    }
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 280.0), Sense::hover());
    if state.snapshot.clips.is_empty() {
        home::no_clips(ui, state, rect);
    } else if favorites && state.search_query.trim().is_empty() {
        empty(
            ui,
            rect,
            Icon::Star,
            tr_ui("No favorites yet"),
            tr_ui("Click the star on a clip to keep it here"),
        );
    } else {
        empty(
            ui,
            rect,
            Icon::Search,
            tr_ui("No clips found"),
            tr_ui("Try another filter or search"),
        );
    }
}

pub fn render_folders(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64) {
    page(ui, library_scroll(state), |ui| {
        page_title(ui, tr_ui("Game Folders"));
        let root = state.snapshot.config.clips_folder.clone();
        let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), Sense::hover());
        let text = format!("{} {root}", tr_ui("Storage Root:"));
        text_fit(ui, row.left(), row.center().y, &text, label_font(), ink_muted(), row.width());
        ui.add_space(16.0);
        if !state.snapshot_loaded {
            return;
        }
        let mut games = state.dynamic_games();
        games.sort_by_key(|g| std::cmp::Reverse(g.clip_count));
        if games.is_empty() {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 240.0), Sense::hover());
            let text = tr_ui("No game folders yet. Saved clips are organized automatically by game.");
            empty(ui, rect, Icon::Folder, tr_ui("No games yet"), text);
            return;
        }
        let cols = columns(ui.available_width());
        let col = (ui.available_width() - gap() * (cols - 1) as f32) / cols as f32;
        for chunk in games.chunks(cols) {
            let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 119.0), Sense::hover());
            for (i, game) in chunk.iter().enumerate() {
                let left = row.left() + i as f32 * (col + gap());
                let rect = Rect::from_min_size(Pos2::new(left, row.top()), Vec2::new(col, 119.0));
                folder_card(ui, state, rect, game, now_secs);
            }
            ui.add_space(gap());
        }
    });
}

fn folder_card(ui: &mut Ui, state: &mut RewindUiState, rect: Rect, game: &GameDeckSummary, now_secs: f64) {
    let id = Id::new(("v2_folder", &game.name));
    let hit = click(ui, rect, id, &game.name, true);
    ui.painter()
        .rect_filled(rect, Rounding::same(17.0), hit.fill(glass(surface_1())));
    let file = state
        .snapshot
        .clips
        .iter()
        .find(|c| c.game == game.name)
        .map(|c| c.file_path.clone())
        .unwrap_or_default();
    let folder = std::path::Path::new(&file)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let icon = Rect::from_min_size(rect.min + Vec2::splat(15.0), Vec2::splat(32.0));
    game_icon(ui, state, icon, &game.name, 9.0);
    let x = icon.right() + 11.0;
    let open = Rect::from_center_size(Pos2::new(rect.right() - 30.0, icon.center().y), Vec2::splat(30.0));
    let room = open.left() - 8.0 - x;
    text_fit(ui, x, icon.center().y, &game.name, font(13.5, Weight::SemiBold), ink(), room);
    let (left, width) = (rect.left() + 15.0, rect.width() - 30.0);
    text_fit(ui, left, rect.top() + 68.0, &folder, caption_font(), INK_DIM, width);
    let stats = format!("{} • {}", clip_count(game.clip_count), size_text(game.total_bytes));
    text_fit(ui, left, rect.top() + 93.0, &stats, label_font(), ink_muted(), width);
    let label = tr_ui("Show folder location");
    let show = click(ui, open, id.with("open"), label, true);
    ui.painter()
        .rect_filled(open, Rounding::same(9.0), show.fill(on_card(surface_2())));
    icon_at(ui, open.center(), 15.0, Icon::Folder, show.muted_to_ink());
    let clicked = show.clicked();
    tip(show.resp, label, "");
    if clicked {
        reveal_clip_with_toast(state, &file, now_secs);
    } else if hit.clicked() {
        set_filter(state, FilterPill::Game(game.name.clone()));
        state.navigate(NavTab::AllClips);
    }
}

pub fn empty(ui: &Ui, rect: Rect, icon: Icon, title: &str, text: &str) {
    dashed_box(ui, rect, 20.0);
    let c = rect.center();
    icon_at(ui, Pos2::new(c.x, c.y - 54.0), 26.0, icon, ink_muted());
    let title = small_title(ui, title, rect.width() - 32.0);
    paint_galley(ui, c.x - title.size().x * 0.5, c.y - 12.0, title);
    let text = fit_text_width(ui.painter(), text, body_font(), rect.width() - 32.0);
    let w = text_w(ui, &text, body_font());
    text_left(ui, c.x - w * 0.5, c.y + 16.0, &text, body_font(), ink_muted());
}

fn chip_h() -> f32 {
    pick(36.0, 29.0)
}

fn chip_gap() -> f32 {
    pick(2.0, 6.0)
}

fn chip_fill(ui: &Ui, id: Id, hit: &Hit, selected: bool) -> Color32 {
    if !refresh() {
        return hit.fill(Color32::TRANSPARENT);
    }
    let on = ui
        .ctx()
        .animate_bool_with_time(id.with("selected"), selected, HOVER_SECS);
    over(hit.fill(glass(surface_2())), selected_fill(), on)
}

fn favorites_chip(ui: &mut Ui, state: &mut RewindUiState, x: f32, cy: f32) -> f32 {
    let label = tr_ui("Favorites");
    let w = text_w(ui, label, label_font()) + 41.0;
    let rect = Rect::from_min_size(Pos2::new(x, cy - chip_h() * 0.5), Vec2::new(w, chip_h()));
    let id = Id::new(("v1_filter", "Favorites"));
    let selected = state.filter_pill == FilterPill::Favorites;
    let hit = click(ui, rect, id, label, true);
    ui.painter()
        .rect_filled(rect, Rounding::same(9.0), chip_fill(ui, id, &hit, selected));
    icon_at(ui, Pos2::new(x + 17.0, cy), 13.0, Icon::StarFilled, if selected { SHELL } else { GOLD });
    text_left(ui, x + 29.0, cy, label, label_font(), selected_ink(ui, id, &hit, selected));
    if hit.clicked() {
        set_filter(state, FilterPill::Favorites);
    }
    rect.right() + chip_gap()
}

fn view_switch(ui: &mut Ui, state: &mut RewindUiState, rect: Rect) {
    ui.painter()
        .rect_filled(rect, Rounding::same(9.0), glass(surface_2()));
    for (i, (mode, icon, label)) in [
        (ViewMode::Grid, Icon::Grid, "Grid view"),
        (ViewMode::List, Icon::List, "List view"),
    ]
    .into_iter()
    .enumerate()
    {
        let half = Rect::from_min_size(
            rect.min + Vec2::new(rect.width() * 0.5 * i as f32, 0.0),
            Vec2::new(rect.width() * 0.5, rect.height()),
        );
        let selected = state.view_mode == mode;
        let id = Id::new(("v2_view", label));
        let hit = click(ui, half, id, tr_ui(label), true);
        let base = if selected { track() } else { Color32::TRANSPARENT };
        ui.painter()
            .rect_filled(half.shrink(3.0), Rounding::same(6.5), hit.fill(base));
        let color = if selected { ink() } else { hit.muted_to_ink() };
        icon_at(ui, half.center(), 15.0, icon, color);
        if hit.clicked() {
            state.view_mode = mode;
        }
        tip(hit.resp, tr_ui(label), "");
    }
}

pub fn filters(ui: &mut Ui, state: &mut RewindUiState) {
    let height = pick(40.0, 30.0);
    let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let cy = row.center().y;
    let mut right = row.right();
    if refresh() {
        let switch = Rect::from_min_max(Pos2::new(right - 62.0, row.top()), Pos2::new(right, row.bottom()));
        view_switch(ui, state, switch);
        right = switch.left() - 6.0;
    } else if state.filter_pill == FilterPill::Favorites {
        state.filter_pill = FilterPill::AllClips;
    }
    let sort = Rect::from_min_max(
        Pos2::new(right - pick(120.0, 104.0), row.top()),
        Pos2::new(right, row.bottom()),
    );
    sort_menu(ui, state, sort);

    let mark = ui.painter().add(Shape::Noop);
    let mut x = row.left();
    for (filter, label) in [
        (FilterPill::AllClips, "All Clips"),
        (FilterPill::AutoClips, "Auto Clips"),
    ] {
        if refresh() && filter == FilterPill::AutoClips && state.active_tab != NavTab::Favorites {
            x = favorites_chip(ui, state, x, cy);
        }
        let label = if refresh() && state.active_tab == NavTab::Favorites && label == "All Clips" {
            "All"
        } else {
            label
        };
        let w = text_w(ui, tr_ui(label), label_font()) + pick(28.0, 22.0);
        let rect = Rect::from_min_size(Pos2::new(x, cy - chip_h() * 0.5), Vec2::new(w, chip_h()));
        x += w + chip_gap();
        let selected = state.filter_pill == filter;
        if selected && !refresh() {
            highlight(ui, mark, Id::new("v1_filters"), label, rect, 18.0);
        }
        let id = Id::new(("v1_filter", label));
        let hit = click(ui, rect, id, tr_ui(label), true);
        let round = Rounding::same(pick(18.0, 9.0));
        ui.painter()
            .rect_filled(rect, round, chip_fill(ui, id, &hit, selected));
        let color = selected_ink(ui, id, &hit, selected);
        ui.painter()
            .text(rect.center(), egui::Align2::CENTER_CENTER, tr_ui(label), label_font(), color);
        if hit.clicked() {
            set_filter(state, filter);
        }
    }

    let mut games = state.dynamic_games();
    games.sort_by_key(|g| std::cmp::Reverse(g.clip_count));
    let imported = games
        .iter()
        .position(|g| g.name.eq_ignore_ascii_case("Imported"))
        .map(|i| games.remove(i).name);
    if games.is_empty() && imported.is_none() {
        return;
    }
    let painter = ui.painter().clone();
    let width_of = move |name: &str| {
        painter.layout_no_wrap(name.to_owned(), label_font(), ink()).size().x + 48.0
    };
    let imported_w = imported.as_ref().map_or(0.0, |n| width_of(n) + 23.0);
    let limit = sort.left() - 16.0 - imported_w;
    x = divider(ui, x, cy);
    let total: f32 = games.iter().map(|g| width_of(&g.name) + chip_gap()).sum();
    let more_w = text_w(ui, &format!("99 {}", tr_ui("more")), label_font()) + 49.0;
    let room = if x + total <= limit { limit } else { limit - more_w };
    let mut shown = 0;
    let mut end = x;
    for game in &games {
        let w = width_of(&game.name);
        if end + w > room {
            break;
        }
        end += w + chip_gap();
        shown += 1;
    }
    if let FilterPill::Game(current) = &state.filter_pill {
        if let Some(at) = games.iter().position(|g| &g.name == current) {
            if at >= shown && shown > 0 {
                let game = games.remove(at);
                games.insert(shown - 1, game);
            }
        }
    }
    for game in &games[..shown] {
        let w = width_of(&game.name).min(room - x);
        x = game_filter(ui, state, mark, x, cy, w, &game.name) + chip_gap();
    }
    let rest = &games[shown..];
    if !rest.is_empty() {
        let id = Id::new("v1_more_filters");
        let label = format!("{} {}", rest.len(), tr_ui("more"));
        let w = text_w(ui, &label, label_font()) + 49.0;
        let rect = Rect::from_min_size(Pos2::new(x, cy - chip_h() * 0.5), Vec2::new(w, chip_h()));
        let hit = click(ui, rect, id, &label, true);
        let open = popup_open(ui.ctx(), id);
        let fill = if open { glass(pick(surface_3(), track())) } else { hit.fill(glass(pick(surface_1(), surface_2()))) };
        ui.painter()
            .rect_filled(rect, Rounding::same(pick(18.0, 9.0)), fill);
        text_left(ui, rect.left() + 14.0, cy, &label, label_font(), ink());
        chevron(ui, Pos2::new(rect.right() - 20.5, cy), id);
        if hit.clicked() {
            set_popup(ui.ctx(), id, !open);
        }
        if let Some(game) = more_games_menu(ui.ctx(), state, id, rect, rest) {
            set_filter(state, FilterPill::Game(game));
        }
        x = rect.right() + chip_gap();
    }
    if let Some(name) = imported {
        x = divider(ui, x, cy);
        game_filter(ui, state, mark, x, cy, imported_w - 23.0, &name);
    }
}

fn divider(ui: &Ui, x: f32, cy: f32) -> f32 {
    ui.painter()
        .vline(x + 10.0, cy - 10.0..=cy + 10.0, Stroke::new(1.0_f32, surface_3()));
    x + 21.0
}

pub fn set_filter(state: &mut RewindUiState, filter: FilterPill) {
    state.clear_clip_selection();
    state.filter_pill = filter;
}

fn game_filter(
    ui: &mut Ui,
    state: &mut RewindUiState,
    mark: egui::layers::ShapeIdx,
    x: f32,
    cy: f32,
    w: f32,
    game: &str,
) -> f32 {
    let filter = FilterPill::Game(game.to_owned());
    let selected = state.filter_pill == filter;
    let rect = Rect::from_min_size(Pos2::new(x, cy - chip_h() * 0.5), Vec2::new(w, chip_h()));
    let id = Id::new(("v1_game_filter", game));
    let hit = click(ui, rect, id, game, true);
    if selected && !refresh() {
        highlight(ui, mark, Id::new("v1_filters"), game, rect, 18.0);
    }
    ui.painter()
        .rect_filled(rect, Rounding::same(pick(18.0, 9.0)), chip_fill(ui, id, &hit, selected));
    let icon = Rect::from_min_size(Pos2::new(x + 11.0, cy - 10.0), Vec2::splat(20.0));
    game_icon(ui, state, icon, game, 6.0);
    let color = selected_ink(ui, id, &hit, selected);
    text_fit(ui, x + 39.0, cy, game, label_font(), color, w - 48.0 + 1.0);
    if hit.clicked() {
        set_filter(state, if selected { FilterPill::AllClips } else { filter });
    }
    rect.right()
}

pub fn more_games_menu(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    id: Id,
    anchor: Rect,
    games: &[GameDeckSummary],
) -> Option<String> {
    let query_id = id.with("query");
    let picked = popup(ctx, id, anchor, 300.0, false, false, |ui| {
        let mut query = ui.data(|d| d.get_temp::<String>(query_id)).unwrap_or_default();
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 38.0), Sense::hover());
        ui.painter().rect_filled(rect, Rounding::same(10.0), surface_3());
        search_field(ui, rect, id.with("search"), &mut query, tr_ui("Search games"), 10.0, surface_3());
        ui.add_space(8.0);
        let mut picked = None;
        let needle = query.trim().to_lowercase();
        for game in games.iter().filter(|g| g.name.to_lowercase().contains(&needle)) {
            let (rect, hit) = menu_row(ui, id.with(&game.name), &game.name, true, 42.0, false);
            let cy = rect.center().y;
            let icon = Rect::from_min_size(Pos2::new(rect.left() + 10.0, cy - 12.0), Vec2::splat(24.0));
            game_icon(ui, state, icon, &game.name, 7.0);
            let count = clip_count(game.clip_count);
            let count_rect = text_right(ui, rect.right() - 20.0, cy, &count, caption_font(), ink_muted());
            text_fit(
                ui,
                rect.left() + 46.0,
                cy,
                &game.name,
                label_font(),
                ink(),
                count_rect.left() - rect.left() - 58.0,
            );
            if hit.clicked() {
                picked = Some(game.name.clone());
            }
        }
        ui.data_mut(|d| d.insert_temp(query_id, query));
        picked
    })
    .flatten();
    if picked.is_some() {
        set_popup(ctx, id, false);
        ctx.data_mut(|d| d.remove::<String>(query_id));
    }
    picked
}

pub fn clip_count(n: usize) -> String {
    format!("{n} {}", tr_ui(if n == 1 { "clip" } else { "clips" }))
}

pub fn size_text(bytes: u64) -> String {
    let gb = bytes as f64 / 1024.0_f64.powi(3);
    if gb >= 0.8 {
        format!("{gb:.2} GB")
    } else {
        format!("{:.0} MB", bytes as f64 / 1024.0_f64.powi(2))
    }
}

fn sort_menu(ui: &mut Ui, state: &mut RewindUiState, rect: Rect) {
    let id = Id::new("v1_sort");
    let label = tr_ui(state.sort_order.label());
    let hit = click(ui, rect, id, label, true);
    let open = popup_open(ui.ctx(), id);
    let fill = if open { glass(pick(surface_3(), track())) } else { hit.fill(glass(surface_2())) };
    ui.painter()
        .rect_filled(rect, Rounding::same(pick(20.0, 9.0)), fill);
    let left = pick(16.0, 12.0);
    text_fit(ui, rect.left() + left, rect.center().y, label, label_font(), ink(), pick(76.0, 68.0));
    chevron(ui, Pos2::new(rect.right() - 18.5, rect.center().y), id);
    if hit.clicked() {
        set_popup(ui.ctx(), id, !open);
    }
    popup(ui.ctx(), id, rect, 220.0, true, false, |ui| {
        for (i, (group, orders)) in [
            ("Date", &[SortOrder::Newest, SortOrder::Oldest][..]),
            ("Length", &[SortOrder::Longest, SortOrder::Shortest][..]),
            ("Size", &[SortOrder::Largest][..]),
        ]
        .into_iter()
        .enumerate()
        {
            if i > 0 {
                line(ui, 1.0);
            }
            menu_note(ui, tr_ui(group));
            for order in orders {
                if menu_pick(
                    ui,
                    id.with(order.label()),
                    tr_ui(order.label()),
                    state.sort_order == *order,
                ) {
                    state.sort_order = *order;
                    set_popup(ui.ctx(), id, false);
                }
            }
        }
    });
}

fn game_header(ui: &mut Ui, state: &mut RewindUiState, game: &str, clips: &[ClipRecord], now_secs: f64) {
    let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::hover());
    let cy = row.center().y;
    let bytes: u64 = clips.iter().map(|c| c.size_bytes).sum();
    let stats = format!("{} {} {}", clip_count(clips.len()), pick("·", "•"), size_text(bytes));
    let stats = text_right(ui, row.right(), cy, &stats, label_font(), ink_muted());
    let title = small_title(ui, game, row.width() * 0.4);
    let title = paint_galley(ui, row.left(), cy, title);
    if let Some(clip) = clips.first() {
        let folder = std::path::Path::new(&clip.file_path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let left = title.right() + 16.0;
        let folder = fit_text_width(ui.painter(), &folder, label_font(), stats.left() - left - 40.0);
        let w = text_w(ui, &folder, label_font()) + 24.0;
        let rect = Rect::from_min_size(Pos2::new(left, cy - 12.0), Vec2::new(w, 24.0));
        let hit = click(ui, rect, Id::new("v1_game_folder"), tr_ui("Show folder location"), true);
        icon_at(ui, Pos2::new(left + 8.0, cy), 16.0, Icon::Folder, hit.muted_to_ink());
        text_left(ui, left + 24.0, cy, &folder, label_font(), hit.muted_to_ink());
        if hit.clicked() {
            reveal_clip_with_toast(state, &clip.file_path, now_secs);
        }
        tip(hit.resp, tr_ui("Show folder location"), "");
    }
    ui.add_space(pick(24.0, 12.0));
}

pub fn clip_grid(
    ui: &mut Ui,
    state: &mut RewindUiState,
    clips: &[ClipRecord],
    now_secs: f64,
    salt: &'static str,
) {
    let selecting = !state.selected_clips.is_empty();
    if state.selected_clip_id.is_none()
        && state.rename_modal_clip.is_none()
        && state.cloud_delete.is_none()
        && !state.show_close_recording_notice
        && state.clip_context_menu.is_none()
        && !popup_was_open(ui.ctx())
        && !ui.ctx().wants_keyboard_input()
    {
        let (esc, all) = ui.input(|i| {
            (
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::A) && i.modifiers.command,
            )
        });
        if esc && selecting {
            state.clear_clip_selection();
        } else if all {
            state.bulk_delete_confirm = false;
            state.selected_clips = clips.iter().map(|c| c.id).collect();
            state.clip_select_anchor = Some(0);
        }
    }
    let width = ui.available_width();
    let list = refresh() && state.view_mode == ViewMode::List;
    let cols = if list { 1 } else { columns(width) };
    state.controller_nav.grid_cols = cols;
    let card_w = (width - gap() * (cols - 1) as f32) / cols as f32;
    let card_h = match (list, refresh()) {
        (true, _) => 56.0,
        (_, true) => (card_w - 10.0) * 9.0 / 16.0 + 64.0,
        _ => card_w * 9.0 / 16.0 + 50.0,
    };
    let row_h = card_h + if list { 6.0 } else { pick(24.0, 12.5) };
    let rows = clips.len().div_ceil(cols);
    let (area, _) = ui.allocate_exact_size(
        Vec2::new(width, rows as f32 * row_h),
        Sense::hover(),
    );
    if state.controller_nav.active
        && state.controller_nav.scroll_to_focused
        && state.controller_nav.focused_clip_idx < clips.len()
    {
        let frow = state.controller_nav.focused_clip_idx / cols;
        let frect = Rect::from_min_size(
            Pos2::new(area.left(), area.top() + frow as f32 * row_h),
            Vec2::new(width, card_h),
        );
        ui.scroll_to_rect(frect, Some(egui::Align::Center));
        state.controller_nav.scroll_to_focused = false;
    }
    let view = ui.clip_rect();
    let moves = motion::grid(
        ui.ctx(),
        Id::new((salt, state.active_tab as u8)),
        clips,
        cols,
        Vec2::new(card_w + gap(), row_h),
        egui::Rangef::new(view.top() - area.top(), view.bottom() - area.top()),
    );
    let opacity = ui.opacity();
    let mut used = false;
    let first = ((view.top() - area.top()) / row_h).floor() as usize;
    let end = ((view.bottom() - area.top()) / row_h).ceil() as usize;
    for row in first..end.min(rows) {
        let top = area.top() + row as f32 * row_h;
        if top > view.bottom() || top + card_h < view.top() {
            continue;
        }
        for col in 0..cols {
            let idx = row * cols + col;
            if idx >= clips.len() {
                break;
            }
            let rect = Rect::from_min_size(
                Pos2::new(area.left() + col as f32 * (card_w + gap()), top),
                Vec2::new(card_w, card_h),
            );
            let (shift, seen) = moves
                .get(&clips[idx].id)
                .copied()
                .unwrap_or((Vec2::ZERO, 1.0));
            ui.set_opacity(opacity * seen);
            used |= clip_card(ui, state, clips, idx, rect.translate(shift), selecting, now_secs, salt);
        }
    }
    ui.set_opacity(opacity);
    if state
        .card_hover_id
        .is_some_and(|id| !clips.iter().any(|c| c.id == id))
    {
        state.card_hover_id = None;
        state.clear_card_preview();
    }
    clear_selection_on_empty_space(ui, state, selecting, used);
}

fn update_preview(
    ui: &Ui,
    state: &mut RewindUiState,
    clip: &ClipRecord,
    over: bool,
    selecting: bool,
    width: f32,
    now_secs: f64,
) -> Option<TextureHandle> {
    let current = state.card_hover_id == Some(clip.id);
    if over != current {
        state.card_hover_id = over.then_some(clip.id);
        state.card_hover_since = now_secs;
        state.clear_card_preview();
    }
    if !over {
        return None;
    }
    ui.data_mut(|d| d.insert_temp(Id::new("medal_card_hover_seen"), true));
    if selecting {
        return None;
    }
    let wait = 0.55 - (now_secs - state.card_hover_since);
    if wait > 0.0 {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(wait));
        return None;
    }
    let path = std::path::Path::new(&clip.file_path);
    if state.card_preview_path.as_deref() != Some(clip.file_path.as_str()) {
        let max_w = ((width * ui.ctx().pixels_per_point()) as u32).clamp(480, 960);
        state.card_preview =
            rewind::player::PreviewPlaybackDecoder::open(path, max_w, Some(ui.ctx().clone()));
        state.card_preview_audio = if state.card_preview_muted {
            None
        } else {
            rewind::player::PreviewAudioPlayer::start(path, clip.duration_secs)
        };
        state.card_preview_path = Some(clip.file_path.clone());
        state.card_preview_tex = None;
    }
    let frame = state.card_preview.as_ref().and_then(|d| d.take_latest());
    if let Some((_, w, h, rgba)) = frame {
        let size = [w as usize, h as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
        match state.card_preview_tex.as_mut() {
            Some((p, tex)) if p == &clip.file_path && tex.size() == size => {
                tex.set(image, egui::TextureOptions::LINEAR);
            }
            _ => {
                let tex = ui.ctx().load_texture(
                    format!("card_preview_{}", clip.id),
                    image,
                    egui::TextureOptions::LINEAR,
                );
                state.card_preview_tex = Some((clip.file_path.clone(), tex));
            }
        }
    }
    state
        .card_preview_tex
        .as_ref()
        .filter(|(p, _)| p == &clip.file_path)
        .map(|(_, t)| t.clone())
}

pub fn round_button(ui: &Ui, center: Pos2, id: Id, icon: Icon, label: &str, alpha: f32) -> Hit {
    let rect = Rect::from_center_size(center, Vec2::splat(30.0));
    let hit = click(ui, rect, id, label, true);
    let shade = black(0.65 + 0.2 * hit.hover).gamma_multiply(alpha);
    ui.painter().circle_filled(center, 15.0, shade);
    icon_at(ui, center, 16.0, icon, ink().gamma_multiply(alpha));
    hit
}

#[allow(clippy::too_many_arguments)]
fn clip_card(
    ui: &mut Ui,
    state: &mut RewindUiState,
    clips: &[ClipRecord],
    idx: usize,
    rect: Rect,
    selecting: bool,
    now_secs: f64,
    salt: &'static str,
) -> bool {
    let clip = &clips[idx];
    let id = Id::new(("v1_card", salt, clip.id));
    let list = refresh() && state.view_mode == ViewMode::List;
    let picture = if list {
        Rect::from_min_size(rect.min + Vec2::splat(7.0), Vec2::new(74.7, 42.0))
    } else {
        let inset = pick(0.0, 5.0);
        let w = rect.width() - 2.0 * inset;
        Rect::from_min_size(rect.min + Vec2::splat(inset), Vec2::new(w, w * 9.0 / 16.0))
    };
    let picture_round = if list { 7.5 } else { picture_round() };
    if idx == 0 {
        ui.data_mut(|d| d.insert_temp(Id::new("tour_first_clip_rect"), rect));
    }
    let title = friendly_clip_title(&clip.title, &clip.game);
    let card = click(ui, rect, id, &title, true);
    crate::ui::pad::register_card(state, id, clip.id, idx);
    let menu_here = state.clip_context_menu.is_some_and(|(c, _)| c == clip.id);
    let over = ui.rect_contains_pointer(rect) || menu_here || card.resp.has_focus();
    let show = ui
        .ctx()
        .animate_bool_with_time(id.with("controls"), over && !selecting, HOVER_SECS);
    let pointer_on_cards = ui.rect_contains_pointer(ui.clip_rect());
    let previewed = match state.clip_context_menu {
        Some(_) => menu_here,
        None if pointer_on_cards => ui.rect_contains_pointer(rect),
        None => card.resp.has_focus(),
    };
    let preview = update_preview(ui, state, clip, previewed, selecting, rect.width(), now_secs);
    let card_round = if list { 13.0 } else { 17.0 };
    if refresh() {
        ui.painter()
            .rect_filled(rect, Rounding::same(card_round), card.fill(glass(surface_1())));
    }
    let round = Rounding::same(picture_round);
    let art = preview.or_else(|| state.get_or_load_thumbnail(ui.ctx(), &clip.thumb_path));
    let tint = loaded(ui, id, art.is_some());
    if !motion::card_flies(ui.ctx(), clip.id, picture) {
        if tint != Color32::WHITE {
            ui.painter()
                .rect_filled(picture, round, pick(surface_1(), surface_2()));
        }
        if let Some(tex) = art {
            let uv = medal_cover_uv(tex.size_vec2(), picture.size());
            widgets::picture(ui, tex.id(), picture, picture_round, uv, tint);
        }
    }
    let selected = state.clip_selected(clip.id);
    let watched = state.last_watched_clip_id == Some(clip.id)
        && state.selected_clip_id.is_none()
        && !selected;
    let ring = ui
        .ctx()
        .animate_bool_with_time(id.with("selected"), selected, HOVER_SECS);
    if watched && !motion::card_flies(ui.ctx(), clip.id, picture) {
        let dim = 1.0 - show * 0.55;
        ui.painter()
            .rect_filled(picture, round, black(0.46 * dim));
        let show_watched_ring = !crate::ui::pad::is_active(ui.ctx());
        let edge = Stroke::new(2.0_f32, accent().main);
        if list {
            if show_watched_ring {
                ui.painter()
                    .rect_stroke(rect.shrink(1.0), Rounding::same(card_round - 1.0), edge);
            }
        } else {
            if show_watched_ring {
                ui.painter().rect_stroke(
                    picture.shrink(1.0),
                    Rounding::same((picture_round - 1.0).max(0.0)),
                    edge,
                );
            }
            let lbl = tr_ui("Just watched");
            let f = font(14.5, Weight::SemiBold);
            let c = picture.center();
            ui.painter().text(
                c + Vec2::new(0.0, 1.0),
                egui::Align2::CENTER_CENTER,
                lbl,
                f.clone(),
                black(0.6),
            );
            ui.painter()
                .text(c, egui::Align2::CENTER_CENTER, lbl, f, ink());
        }
    }
    if ring > 0.0 && refresh() {
        let edge = Stroke::new(2.0_f32, accent().main.gamma_multiply(ring));
        ui.painter()
            .rect_stroke(rect.shrink(1.0), Rounding::same(card_round - 1.0), edge);
    } else if ring > 0.0 {
        ui.painter().rect_stroke(
            picture.expand(1.0),
            Rounding::same(17.0),
            Stroke::new(2.0_f32, ink().gamma_multiply(ring)),
        );
    }

    let length = clip.duration_str();
    let length_w = text_w(ui, &length, micro_font()) + 16.0;
    let length_rect = Rect::from_min_size(
        Pos2::new(picture.right() - 12.0 - length_w, picture.bottom() - 35.0),
        Vec2::new(length_w, 22.0),
    );
    if !list {
        ui.painter()
            .rect_filled(length_rect, Rounding::same(6.0), black(0.75));
        ui.painter().text(
            length_rect.center(),
            egui::Align2::CENTER_CENTER,
            length,
            micro_font(),
            ink(),
        );
    }

    let mut used = false;
    let circle_t = ui
        .ctx()
        .animate_bool_with_time(id.with("selecting"), selecting, HOVER_SECS)
        .max(show);
    if clip.auto_clip && !list {
        let label = auto_clip_badge_text(clip);
        let w = text_w(ui, &label, micro_font()) + 26.0;
        let badge = Rect::from_min_size(
            Pos2::new(picture.left() + 12.0 + 32.0 * circle_t, picture.top() + 12.0),
            Vec2::new(w, 22.0),
        );
        ui.painter().rect_filled(badge, Rounding::same(6.0), black(0.75));
        ui.painter()
            .circle_filled(Pos2::new(badge.left() + 10.5, badge.center().y), 2.5, ink());
        text_left(ui, badge.left() + 18.0, badge.center().y, &label, micro_font(), ink());
    }
    if circle_t > 0.01 {
        let center = if list {
            picture.center()
        } else {
            picture.left_top() + Vec2::splat(23.0)
        };
        let hit = click(
            ui,
            Rect::from_center_size(center, Vec2::splat(34.0)),
            id.with("select"),
            tr_ui("Select"),
            true,
        );
        if ring < 1.0 {
            ui.painter().circle(
                center,
                10.5,
                black(0.35 + 0.3 * hit.hover).gamma_multiply(circle_t),
                Stroke::new(1.7_f32, ink().gamma_multiply(circle_t)),
            );
        }
        if ring > 0.0 {
            let (fill, mark) = pick((ink(), Color32::BLACK), (accent().button, accent().on_button));
            ui.painter().circle_filled(center, 11.0, fill.gamma_multiply(ring));
            icon_at(ui, center, 14.0, Icon::Check, mark.gamma_multiply(ring));
        }
        if hit.clicked() {
            apply_clip_click(state, clips, idx, false, ui.input(|i| i.modifiers.shift));
            used = true;
        }
    }
    let star_t = if clip.favorite { 1.0 } else { show };
    let star = if list {
        Pos2::new(rect.right() - 26.0, rect.center().y)
    } else {
        Pos2::new(picture.right() - 25.0, picture.top() + 25.0)
    };
    if refresh() && show > 0.01 {
        let label = tr_ui("Show folder location");
        let center = star - Vec2::new(36.0, 0.0);
        let hit = round_button(ui, center, id.with("folder"), Icon::Folder, label, show);
        if hit.clicked() {
            reveal_clip_with_toast(state, &clip.file_path, now_secs);
            used = true;
        }
        tip(hit.resp, label, "");
    }
    if star_t > 0.01 {
        let center = star;
        let (icon, label) = if clip.favorite {
            (Icon::StarFilled, "Unfavorite")
        } else {
            (Icon::Star, "Favorite")
        };
        let hit = round_button(ui, center, id.with("star"), icon, tr_ui(label), star_t);
        if hit.clicked() {
            state.dispatch_ipc(IpcRequest::ToggleFavorite { id: clip.id }, now_secs);
            used = true;
        }
        tip(hit.resp, tr_ui(label), "");
    }
    if show > 0.01 && !list {
        let center = Pos2::new(picture.left() + 25.0, picture.bottom() - 25.0);
        let (icon, label) = if state.card_preview_muted {
            (Icon::SoundOff, "Unmute")
        } else {
            (Icon::SoundOn, "Mute")
        };
        let hit = round_button(ui, center, id.with("mute"), icon, tr_ui(label), show);
        if hit.clicked() {
            state.card_preview_muted = !state.card_preview_muted;
            state.card_preview_audio = if !state.card_preview_muted
                && state.card_preview_path.as_deref() == Some(clip.file_path.as_str())
            {
                rewind::player::PreviewAudioPlayer::start(
                    std::path::Path::new(&clip.file_path),
                    clip.duration_secs,
                )
            } else {
                None
            };
            used = true;
        }
        tip(hit.resp, tr_ui(label), "");
    }

    if refresh() {
        card_text(ui, state, clip, &title, rect, picture, list);
    } else {
        let text_x = rect.left() + 4.0;
        let text_max = rect.width() - 8.0;
        text_fit(ui, text_x, picture.bottom() + 21.5, &title, body_font(), ink(), text_max);
        let meta = format!("{} · {}", clip.game, clip_age(clip));
        text_fit(ui, text_x, picture.bottom() + 42.0, &meta, caption_font(), ink_muted(), text_max);
    }

    if clip.cloud_local_deleted || (state.snapshot.config.cloud.enabled && clip.cloud_url.is_some()) {
        let badge_txt = if clip.cloud_local_deleted {
            tr_ui("Cloud Only")
        } else {
            tr_ui("Cloud")
        };
        let bw = text_w(ui, badge_txt, caption_font()) + 14.0;
        let br = Rect::from_min_size(
            Pos2::new(picture.left() + 8.0, picture.top() + 8.0),
            Vec2::new(bw, 20.0),
        );
        ui.painter()
            .rect_filled(br, Rounding::same(6.0), black(0.72));
        text_left(ui, br.left() + 7.0, br.center().y, badge_txt, caption_font(), ink());
    }
    if card.resp.secondary_clicked() {
        if let Some(pos) = ui.ctx().pointer_interact_pos() {
            state.clip_context_menu = Some((clip.id, pos));
            set_popup(ui.ctx(), clip_menu_id(), true);
        }
        return true;
    }
    if card.clicked() && !used {
        let (ctrl, shift) = ui.input(|i| (i.modifiers.command, i.modifiers.shift));
        if ctrl || shift || selecting {
            apply_clip_click(state, clips, idx, ctrl, shift);
        } else if clip.cloud_local_deleted {
            if let Some(url) = clip.cloud_url.as_deref() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
            }
        } else {
            state.open_clip_modal_with_ctx(ui.ctx(), clip, now_secs);
        }
        return true;
    }
    used
}

fn card_text(
    ui: &mut Ui,
    state: &mut RewindUiState,
    clip: &ClipRecord,
    title: &str,
    rect: Rect,
    picture: Rect,
    list: bool,
) {
    let name_font = font(13.5, Weight::SemiBold);
    let quality = format!("{}p", clip.height);
    let badge_w = text_w(ui, &quality, micro_font()) + 13.0;
    let meta = format!("{} • {}", clip.game, clip_age(clip));
    if list {
        let x = picture.right() + 13.0;
        let room = rect.right() - 82.0 - x;
        text_fit(ui, x, rect.center().y - 9.0, title, name_font, ink(), room);
        let mut meta = format!("{meta} • {} • {} • {quality}", clip.duration_str(), size_text(clip.size_bytes));
        if clip.auto_clip {
            meta = format!("{meta} • {}", auto_clip_badge_text(clip));
        }
        if state.last_watched_clip_id == Some(clip.id)
            && state.selected_clip_id.is_none()
            && !state.clip_selected(clip.id)
        {
            meta = format!("{meta} • {}", tr_ui("Just watched"));
        }
        text_fit(ui, x, rect.center().y + 9.5, &meta, caption_font(), ink_muted(), room);
        return;
    }
    let x = rect.left() + 12.0;
    text_fit(ui, x, picture.bottom() + 19.0, title, name_font, ink(), rect.width() - 24.0);
    let cy = picture.bottom() + 41.0;
    let icon = Rect::from_min_size(Pos2::new(x, cy - 8.0), Vec2::splat(16.0));
    game_icon(ui, state, icon, &clip.game, 5.0);
    let badge = Rect::from_min_size(
        Pos2::new(rect.right() - 11.0 - badge_w, cy - 9.0),
        Vec2::new(badge_w, 18.0),
    );
    if clip.height > 0 {
        ui.painter()
            .rect_filled(badge, Rounding::same(6.0), surface_2());
        ui.painter()
            .text(badge.center(), egui::Align2::CENTER_CENTER, quality, micro_font(), ink_muted());
    }
    let left = icon.right() + 7.0;
    text_fit(ui, left, cy, &meta, caption_font(), ink_muted(), badge.left() - 8.0 - left);
}

fn clip_menu_id() -> Id {
    Id::new("v1_clip_menu")
}

pub fn open_clip_menu(ctx: &egui::Context) {
    set_popup(ctx, clip_menu_id(), true);
}

pub fn close_clip_menu(ctx: &egui::Context) {
    set_popup(ctx, clip_menu_id(), false);
}

pub fn icon_row(ui: &mut Ui, id: Id, icon: Icon, label: &str, color: Color32, arrow: bool) -> (Rect, Hit) {
    let (rect, hit) = menu_row(ui, id, label, true, menu_h(), false);
    let cy = rect.center().y;
    let icon_color = if color == ink() { hit.muted_to_ink() } else { color };
    icon_at(ui, Pos2::new(rect.left() + 21.0, cy), 18.0, icon, icon_color);
    text_fit(ui, rect.left() + 42.0, cy, label, body_font(), color, rect.width() - 66.0);
    if arrow {
        icon_at(ui, Pos2::new(rect.right() - 16.0, cy), 13.0, Icon::ChevronRight, ink_muted());
    }
    (rect, hit)
}

pub fn render_clip_menu(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    let Some((clip_id, pos)) = state.clip_context_menu else {
        return;
    };
    let menu = clip_menu_id();
    let clip = state.snapshot.clips.iter().find(|c| c.id == clip_id).cloned();
    let (Some(clip), true) = (clip, popup_open(ctx, menu)) else {
        state.clip_context_menu = None;
        return;
    };
    let games_id = menu.with("games");
    let mut done = false;
    popup(
        ctx,
        menu,
        Rect::from_min_size(pos - Vec2::new(0.0, 8.0), Vec2::ZERO),
        242.0,
        false,
        false,
        |ui| {
            let mut row = |ui: &mut Ui, icon, label: &'static str, color| {
                let clicked = icon_row(ui, menu.with(label), icon, tr_ui(label), color, false).1.clicked();
                done |= clicked;
                clicked
            };
            if !clip.cloud_local_deleted
                && state.snapshot.config.clip_editor_enabled
                && row(ui, pick(Icon::Edit, Icon::Scissors), "Open in Editor", ink())
            {
                state.open_clip_modal_with_ctx(ctx, &clip, now_secs);
                state.modal_editor_open = true;
            }
            if refresh() && row(ui, Icon::Edit, "Edit Clip Name", ink()) {
                state.rename_modal_clip = Some((clip_id, clip.title.clone()));
                state.rename_modal_just_opened = true;
            }
            if !clip.cloud_local_deleted && row(ui, Icon::Folder, "Show in folder", ink()) {
                reveal_clip_with_toast(state, &clip.file_path, now_secs);
            }
            if !clip.cloud_local_deleted && row(ui, Icon::Copy, "Copy", ink()) {
                let message = if copy_file_to_clipboard(&clip.file_path) {
                    "Clip copied. Press Ctrl+V to share"
                } else {
                    "Failed to copy clip to clipboard"
                };
                state.status_banner = Some((tr_ui(message).to_owned(), now_secs));
            }
            if state.snapshot.config.cloud.enabled {
                if let Some(url) = clip.cloud_url.clone() {
                    let lbl = if clip.cloud_local_deleted {
                        "Open Cloud Link"
                    } else {
                        "Copy Cloud Link"
                    };
                    if row(ui, Icon::Export, lbl, ink()) {
                        if clip.cloud_local_deleted {
                            ctx.open_url(egui::OpenUrl::new_tab(&url));
                        } else {
                            ctx.copy_text(url);
                            state.status_banner = Some(("Cloud link copied".to_owned(), now_secs));
                        }
                    }
                } else if !clip.cloud_local_deleted
                    && row(ui, Icon::Export, "Upload & Copy Link", ink())
                {
                    state.cloud_start_upload(clip.id, now_secs);
                }
            }
            if !clip.cloud_local_deleted
                && state.has_drive_copy(clip_id)
                && row(ui, Icon::Trash, "Remove from Google Drive", ink())
            {
                state.request_drive_removal(clip_id);
            }
            if !clip.cloud_local_deleted && row(ui, Icon::Export, "Send to Discord", ink()) {
                let preset = rewind::transcoder::preset_for_kind(
                    rewind::transcoder::ExportPresetKind::Discord,
                    state.snapshot.config.custom_export_cap_mb,
                );
                state.start_export(&clip, preset, None, now_secs);
            }
            line(ui, 6.0);
            let (icon, label) = if clip.favorite {
                (Icon::StarFilled, "Unfavorite")
            } else {
                (Icon::Star, "Favorite")
            };
            if row(ui, icon, label, ink()) {
                state.dispatch_ipc(IpcRequest::ToggleFavorite { id: clip_id }, now_secs);
            }
            let (game_rect, game_hit) =
                icon_row(ui, menu.with("Game"), Icon::Games, tr_ui("Game"), ink(), true);
            if (game_hit.resp.hovered() || game_hit.clicked()) && !popup_open(ctx, games_id) {
                set_popup(ctx, games_id, true);
            }
            if row(ui, Icon::Select, "Select", ink()) {
                state.bulk_delete_confirm = false;
                if !state.clip_selected(clip_id) {
                    state.selected_clips.push(clip_id);
                }
            }
            line(ui, 6.0);
            if row(ui, Icon::Trash, "Move to Trash", danger()) {
                state.request_delete(vec![clip_id], None, now_secs);
            }
            if let Some(name) = games_submenu(ctx, state, games_id, game_rect, &clip.game) {
                state.filter_pill = FilterPill::Game(name);
                state.navigate(NavTab::AllClips);
                done = true;
            }
        },
    );
    if done || !popup_open(ctx, menu) {
        set_popup(ctx, menu, false);
        set_popup(ctx, games_id, false);
        state.clip_context_menu = None;
    }
}

fn games_submenu(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    id: Id,
    row: Rect,
    current: &str,
) -> Option<String> {
    let screen = ctx.screen_rect().shrink(8.0);
    let x = if row.right() + 12.0 + 242.0 <= screen.right() {
        row.right() + 12.0
    } else {
        row.left() - 12.0 - 242.0
    };
    let anchor = Rect::from_min_size(Pos2::new(x, row.top() - 16.0), Vec2::ZERO);
    let games = state.dynamic_games();
    popup(ctx, id, anchor, 242.0, false, false, |ui| {
        let mut picked = None;
        for game in games.iter().take(10) {
            let own = game.name == current;
            let (rect, hit) = menu_row(ui, id.with(&game.name), &game.name, true, menu_h(), own);
            let cy = rect.center().y;
            let icon = Rect::from_min_size(Pos2::new(rect.left() + 12.0, cy - 10.0), Vec2::splat(20.0));
            game_icon(ui, state, icon, &game.name, 6.0);
            let color = match own {
                true => pick(ink(), accent().on_button),
                false => hit.muted_to_ink(),
            };
            text_fit(ui, rect.left() + 44.0, cy, &game.name, body_font(), color, rect.width() - 80.0);
            if own {
                icon_at(ui, Pos2::new(rect.right() - 19.0, cy), 14.0, Icon::Check, color);
            }
            if hit.clicked() {
                picked = Some(game.name.clone());
            }
        }
        picked
    })
    .flatten()
}

fn export_selected(state: &mut RewindUiState) {
    let files: Vec<std::path::PathBuf> = state
        .snapshot
        .clips
        .iter()
        .filter(|c| state.selected_clips.contains(&c.id))
        .map(|c| c.file_path.clone().into())
        .collect();
    if files.is_empty() || state.bulk_export_rx.is_some() {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    state.bulk_export_rx = Some(rx);
    std::thread::spawn(move || {
        let Some(dest) = rewind::win_ffi::pick_export_folder_dialog() else {
            return;
        };
        let _ = tx.send(rewind::library::copy_files_into(&files, dest.as_ref()));
    });
}

pub fn render_selection_bar(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    now_secs: f64,
    blocked: bool,
) {
    let active = state.should_show_bulk_action_bar(blocked);
    let id = Id::new("v1_selection_bar");
    let rect_id = Id::new("bulk_bar_rect");
    let (mut y, mut speed, last_count) = ctx
        .data(|d| d.get_temp::<(f32, f32, usize)>(id))
        .unwrap_or((82.0, 0.0, 0));
    let count = if active { state.selected_clips.len() } else { last_count };
    let target = if active { 0.0 } else { 82.0 };
    let (stiffness, damping) = if active { (320.0, 22.0) } else { (240.0, 28.0) };
    let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.033);
    speed += (stiffness * (target - y) - damping * speed) * dt;
    y += speed * dt;
    if motion::reduced() || ((y - target).abs() < 0.15 && speed.abs() < 1.0) {
        (y, speed) = (target, 0.0);
    } else {
        ctx.request_repaint();
    }
    if !active && (blocked || y >= 80.0) {
        (y, speed) = (82.0, 0.0);
    }
    ctx.data_mut(|d| {
        d.insert_temp(id, (y, speed, count));
        d.insert_temp(rect_id, Rect::NOTHING);
    });
    if y >= 80.0 {
        return;
    }

    let all_favorite = state
        .snapshot
        .clips
        .iter()
        .filter(|c| state.selected_clips.contains(&c.id))
        .all(|c| c.favorite);
    let bottom_pad = crate::ui::pad::reserved_bottom(state);
    let shown = egui::Area::new(id)
        .order(Order::Foreground)
        .constrain(false)
        .anchor(
            egui::Align2::CENTER_BOTTOM,
            Vec2::new(pick(0.0, shell::RAIL_W * 0.5), y - 24.0 - bottom_pad),
        )
        .show(ctx, |ui| {
            if !active {
                ui.disable();
            }
            popup_frame(false, 1.0)
                .rounding(Rounding::same(pick(29.0, 15.0)))
                .inner_margin(Margin {
                    left: 20.0,
                    right: 8.0,
                    top: 8.0,
                    bottom: 8.0,
                })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let label = if state.bulk_delete_confirm {
                            format!("{} {} {}", tr_ui("Delete"), clip_count(count), tr_ui("permanently?"))
                        } else {
                            format!("{count} {}", tr_ui("selected"))
                        };
                        let w = text_w(ui, &label, label_font());
                        let (r, _) = ui.allocate_exact_size(Vec2::new(w + 12.0, control_h()), Sense::hover());
                        text_left(ui, r.left(), r.center().y, &label, label_font(), ink());
                        if state.bulk_delete_confirm {
                            if button(ui, Look::OnCard, NO_ICON, tr_ui("Cancel")).clicked() {
                                state.bulk_delete_confirm = false;
                            }
                            let label = tr_ui("Hold to Delete");
                            let icon = left_icon(Icon::Trash);
                            let size = Vec2::new(button_w(ui, icon, label), control_h());
                            let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                            if hold_button_at(ui, r, id.with("delete"), icon, label, surface_3()) {
                                state.request_delete(state.selected_clips.clone(), None, now_secs);
                                state.clear_clip_selection();
                            }
                            return;
                        }
                        if button(ui, Look::OnCard, left_icon(Icon::Folder), tr_ui("Export to Folder")).clicked() {
                            export_selected(state);
                        }
                        let (icon, label) = if all_favorite {
                            (Icon::StarFilled, "Unfavorite")
                        } else {
                            (Icon::Star, "Favorite")
                        };
                        if button(ui, Look::OnCard, left_icon(icon), tr_ui(label)).clicked() {
                            let ids: Vec<i64> = state
                                .snapshot
                                .clips
                                .iter()
                                .filter(|c| c.favorite == all_favorite && state.selected_clips.contains(&c.id))
                                .map(|c| c.id)
                                .collect();
                            for id in ids {
                                state.dispatch_ipc(IpcRequest::ToggleFavorite { id }, now_secs);
                            }
                        }
                        if button(ui, Look::OnCardDanger, left_icon(Icon::Trash), tr_ui("Delete")).clicked() {
                            start_bulk_delete(state, now_secs);
                        }
                        let (r, _) = ui.allocate_exact_size(Vec2::new(1.0, 20.0), Sense::hover());
                        ui.painter().rect_filled(r, Rounding::ZERO, surface_3());
                        let visible_count = state.filtered_clips_arc().len();
                        if count < visible_count
                            && button(ui, Look::Plain, NO_ICON, tr_ui("Select All")).clicked()
                        {
                            state.select_all_visible_clips();
                        }
                        if button(ui, Look::Plain, NO_ICON, tr_ui("Clear")).clicked() {
                            state.clear_clip_selection();
                        }
                    });
                });
        });
    ctx.data_mut(|d| d.insert_temp(rect_id, shown.response.rect));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_columns_at_the_drawn_size_and_fewer_below() {
        assert_eq!(columns(1360.0), 4);
        assert_eq!(columns(1200.0), 4);
        assert_eq!(columns(880.0), 3);
        assert_eq!(columns(600.0), 2);
    }

    #[test]
    fn sizes_read_like_the_design() {
        assert_eq!(size_text(100 * 1024 * 1024), "100 MB");
        assert_eq!(size_text((5.97 * 1024.0_f64.powi(3)) as u64), "5.97 GB");
    }
}
