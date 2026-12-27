use super::*;

pub const TOP_H: f32 = 48.0;
pub const RAIL_W: f32 = 58.0;
const CHIP_H: f32 = 30.0;
const SEARCH_W: f32 = 176.0;

pub fn panel_rect(ctx: &egui::Context) -> Rect {
    let screen = ctx.screen_rect();
    Rect::from_min_max(screen.min + Vec2::new(RAIL_W, TOP_H), screen.max)
}

pub fn paint_background(ctx: &egui::Context, with_image: bool) {
    let screen = ctx.screen_rect();
    let painter = ctx
        .layer_painter(egui::LayerId::background())
        .with_clip_rect(screen);
    let panel = panel_rect(ctx);
    let round = Rounding {
        nw: 20.0,
        ..Rounding::ZERO
    };
    if with_image {
        painter.rect_filled(screen, Rounding::ZERO, canvas().gamma_multiply(0.35));
        let chrome = SHELL.gamma_multiply(0.82);
        let top = Rect::from_min_max(screen.min, Pos2::new(screen.right(), panel.top()));
        painter.rect_filled(top, Rounding::ZERO, chrome);
        let rail = Rect::from_min_max(top.left_bottom(), Pos2::new(panel.left(), screen.bottom()));
        painter.rect_filled(rail, Rounding::ZERO, chrome);
    } else {
        painter.rect_filled(screen, Rounding::ZERO, SHELL);
        painter.rect_filled(panel, round, canvas());
    }
    glow(&painter, panel, if with_image { 0.0 } else { 20.0 });
}

fn glow(painter: &egui::Painter, panel: Rect, corner: f32) {
    const STEPS: usize = 48;
    let a = accent();
    let inner = a.main.gamma_multiply(a.glow);
    let reach = Vec2::new(panel.width() * 0.65, panel.height() * 0.62);
    let shade = |p: Pos2| {
        let d = (p - panel.min) / reach;
        inner.gamma_multiply((1.0 - d.length()).clamp(0.0, 1.0))
    };
    let start = panel.min + Vec2::splat(corner);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(start, shade(start));
    let mut edge: Vec<Pos2> = (0..=STEPS)
        .map(|i| {
            let ang = i as f32 / STEPS as f32 * FRAC_PI_2;
            panel.min + Vec2::new(ang.cos() * reach.x, ang.sin() * reach.y)
        })
        .collect();
    let around = (0..=8).map(|i| {
        let ang = FRAC_PI_2 * 2.0 + i as f32 / 8.0 * FRAC_PI_2;
        start + Vec2::angled(ang) * corner
    });
    edge.extend(around);
    for p in &edge {
        mesh.colored_vertex(*p, shade(*p));
    }
    let n = edge.len() as u32;
    for i in 1..=n {
        mesh.add_triangle(0, i, i % n + 1);
    }
    painter.with_clip_rect(panel).add(Shape::mesh(mesh));
}

fn chip(ui: &Ui, rect: Rect, id: Id, label: &str, open: bool) -> Hit {
    let hit = click(ui, rect, id, label, true);
    let fill = if open { over(glass(surface_2()), open_fill(), 1.0) } else { hit.fill(glass(surface_2())) };
    ui.painter().rect_filled(rect, Rounding::same(9.0), fill);
    hit
}

fn toggle_popup(ui: &Ui, id: Id, hit: &Hit) {
    if hit.clicked() {
        set_popup(ui.ctx(), id, !popup_open(ui.ctx(), id));
    }
}

fn source(state: &RewindUiState) -> (String, &'static str, Color32) {
    let snap = &state.snapshot;
    let target = snap
        .manual_source
        .clone()
        .or_else(|| snap.active_game.clone());
    if state.restarting_from_pid.is_some() || !state.daemon_connected {
        (tr_ui("Starting recorder").to_owned(), "", ink_muted())
    } else if !snap.replay_on && !snap.recording_active {
        let name = target.unwrap_or_else(|| tr_ui("Recorder").to_owned());
        (name, "Paused", recorder_off())
    } else {
        match target {
            Some(name) => (name, "Ready", success()),
            None => (tr_ui("Waiting for game").to_owned(), "", ink_muted()),
        }
    }
}

struct Switch {
    name: &'static str,
    icon: Icon,
    on: bool,
}

fn switches(state: &RewindUiState) -> [Switch; 3] {
    let config = &state.snapshot.config;
    let mic = if config.mic_enabled { Icon::Mic } else { Icon::MicOff };
    [
        Switch { name: "Replay", icon: Icon::Clock, on: state.snapshot.replay_on },
        Switch { name: "Auto Clip", icon: Icon::AutoClipping, on: config.auto_clip.enabled },
        Switch { name: "Mic", icon: mic, on: config.mic_enabled },
    ]
}

fn flip(state: &mut RewindUiState, name: &str, on: bool, now_secs: f64) {
    let request = match name {
        "Mic" => {
            state.snapshot.config.mic_enabled = !on;
            IpcRequest::SetMicEnabled(!on)
        }
        "Auto Clip" => IpcRequest::SetAutoClipEnabled(!on),
        _ => IpcRequest::SetReplay(!on),
    };
    state.dispatch_ipc(request, now_secs);
}

struct Fit {
    state_word: bool,
    keys: bool,
    name: f32,
}

const FITS: [Fit; 4] = [
    Fit { state_word: true, keys: true, name: 240.0 },
    Fit { state_word: true, keys: true, name: 130.0 },
    Fit { state_word: false, keys: true, name: 130.0 },
    Fit { state_word: false, keys: false, name: 110.0 },
];

const OFF_MARK_W: f32 = 19.0;

fn off_mark(ui: &Ui, center: Pos2, icon: Icon) {
    icon_at(ui, center, 14.0, icon, ink_muted());
    if icon != Icon::MicOff {
        let reach = Vec2::new(6.0, 6.0);
        let line = [center - reach, center + reach];
        ui.painter().line_segment(line, Stroke::new(3.5_f32, surface_2()));
        ui.painter().line_segment(line, Stroke::new(1.3_f32, ink_muted()));
    }
}

fn rec_text(state: &RewindUiState) -> String {
    let name = tr_ui("Rec");
    if !state.snapshot.recording_active {
        return name.to_owned();
    }
    let t = state.snapshot.recording_elapsed_secs;
    format!("{name} {}:{:02}", t / 60, t % 60)
}

fn rec_w(ui: &Ui, text: &str) -> f32 {
    let widest: String = text.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect();
    text_w(ui, &widest, label_font()) + 36.0
}

fn rec_chip(ui: &Ui, state: &mut RewindUiState, rect: Rect, text: &str, now_secs: f64) {
    let on = state.snapshot.recording_active;
    let (title, detail) = if on {
        ("Recording", "Click to stop")
    } else {
        ("Record everything", "Click to start a recording")
    };
    let hit = click(ui, rect, Id::new("v2_rec"), tr_ui(title), true);
    hit.resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), on, tr_ui("Rec"))
    });
    let fill = if on { hit.fill_button(DANGER_FILL) } else { hit.fill(glass(surface_2())) };
    ui.painter().rect_filled(rect, Rounding::same(9.0), fill);
    let cy = rect.center().y;
    let (dot, r) = if on { (Color32::WHITE, 4.0) } else { (danger(), 3.5) };
    ui.painter()
        .circle_filled(Pos2::new(rect.left() + 14.0, cy), r, dot);
    let color = if on { Color32::WHITE } else { ink() };
    text_left(ui, rect.left() + 25.0, cy, text, label_font(), color);
    if hit.clicked() {
        state.dispatch_ipc(IpcRequest::ToggleRecording, now_secs);
    }
    tip(hit.resp, tr_ui(title), tr_ui(detail));
}

fn window_buttons(ui: &Ui, ctx: &egui::Context, state: &mut RewindUiState, bar: Rect) -> f32 {
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    let drag = ui.interact(bar, Id::new("v1_bar_drag"), Sense::click_and_drag());
    if drag.drag_started_by(egui::PointerButton::Primary) {
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if drag.double_clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    }
    let mut x = bar.right();
    for (icon, name) in [
        (Icon::Close, "Close"),
        (Icon::Maximize, if maximized { "Restore" } else { "Maximize" }),
        (Icon::Minimize, "Minimize"),
    ] {
        let rect = Rect::from_min_max(Pos2::new(x - 38.0, bar.top()), Pos2::new(x, bar.bottom()));
        x -= 38.0;
        let hit = click(ui, rect, Id::new(("v1_window", name)), tr_ui(name), true);
        let over = if icon == Icon::Close { DANGER_FILL } else { HOVER };
        ui.painter()
            .rect_filled(rect, Rounding::ZERO, over.gamma_multiply(hit.hover));
        icon_at(ui, rect.center(), 12.0, icon, hit.muted_to_ink());
        if hit.clicked() {
            match icon {
                Icon::Close => request_close(ctx, state),
                Icon::Maximize => ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized)),
                _ => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
            }
        }
    }
    x
}

pub fn render_top_bar(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64, blocked: bool) {
    egui::TopBottomPanel::top("v2_top_bar")
        .exact_height(TOP_H)
        .frame(egui::Frame::none())
        .show_separator_line(false)
        .show(ctx, |ui| {
            let bar = ui.max_rect();
            let right = window_buttons(ui, ctx, state, bar) - 8.0;
            if blocked {
                ui.disable();
            }
            let cy = bar.center().y;
            let logo = Rect::from_center_size(Pos2::new(RAIL_W * 0.5, cy), Vec2::splat(26.0));
            let hit = click(ui, logo, Id::new("v1_logo"), tr_ui("Home"), true);
            paint_logo(ui, state, logo, 7.0);
            if hit.clicked() {
                go_to(ctx, state, NavTab::Home);
            }

            let search_id = Id::new("v1_search");
            let asked = ctx.data(|d| d.get_temp::<bool>(search_id.with("open"))).unwrap_or(false);
            let open_search = asked
                || state.active_tab != NavTab::Home
                || !state.search_query.is_empty()
                || ctx.memory(|m| m.has_focus(search_id));

            let (name, word, dot) = source(state);
            let keys = key_labels(&state.snapshot.config.hotkey_save_clip).join("+");
            let clip = tr_ui(state.snapshot.config.clip_length.short_label()).to_owned();
            let rec = rec_text(state);
            let off: Vec<Switch> = switches(state).into_iter().filter(|s| !s.on).collect();
            let short = |fit: &Fit| fit_text_width(ui.painter(), &name, label_font(), fit.name);
            let source_w = |fit: &Fit| {
                let word_w = if fit.state_word && !word.is_empty() {
                    text_w(ui, tr_ui(word), label_font()) + 6.0
                } else {
                    0.0
                };
                let marks = off.len() as f32 * OFF_MARK_W;
                text_w(ui, &short(fit), label_font()) + word_w + marks + 50.0
            };
            let keys_w = |fit: &Fit| {
                if fit.keys && !keys.is_empty() {
                    text_w(ui, &keys, micro_font()) + 20.0
                } else {
                    5.0
                }
            };
            let clip_w = |fit: &Fit| text_w(ui, &clip, label_font()) + keys_w(fit) + 48.0;
            let left_w = |fit: &Fit| 66.0 + source_w(fit) + 6.0 + clip_w(fit) + 6.0 + rec_w(ui, &rec);
            let right_w = CHIP_H * 2.0 + 23.0 + if open_search { SEARCH_W } else { CHIP_H };
            let left = RAIL_W + 13.0;
            let room = right - left;
            let fit = FITS
                .iter()
                .find(|f| left_w(f) + 24.0 + right_w <= room)
                .unwrap_or(&FITS[FITS.len() - 1]);

            let at = |x: f32, w: f32| Rect::from_min_size(Pos2::new(x, cy - CHIP_H * 0.5), Vec2::new(w, CHIP_H));
            back_forward(ui, ctx, state, at(left, 60.0));
            let rect = at(left + 66.0, source_w(fit));
            let id = Id::new("v2_source");
            let open = popup_open(ctx, id);
            let hit = chip(ui, rect, id, &format!("{}: {name}", tr_ui("Recorder")), open);
            ui.painter()
                .circle_filled(Pos2::new(rect.left() + 13.0, cy), 3.5, dot);
            let text = text_left(ui, rect.left() + 24.0, cy, &short(fit), label_font(), ink());
            let mut x = text.right() + 6.0;
            if fit.state_word && !word.is_empty() {
                x = text_left(ui, x, cy, tr_ui(word), label_font(), ink_muted()).right() + 6.0;
            }
            for s in &off {
                off_mark(ui, Pos2::new(x + 8.0, cy), s.icon);
                x += OFF_MARK_W;
            }
            chevron(ui, Pos2::new(rect.right() - 13.0, cy), id);
            toggle_popup(ui, id, &hit);
            if !open {
                let names: Vec<&str> = off.iter().map(|s| tr_ui(s.name)).collect();
                let detail = if off.is_empty() {
                    tr_ui("Click for recorder options").to_owned()
                } else {
                    format!("{}: {}", tr_ui("Off"), names.join(", "))
                };
                tip(hit.resp, &name, &detail);
            }
            source_menu(ctx, state, id, rect, now_secs);
            let source_rect = rect;

            let rect = at(rect.right() + 6.0, clip_w(fit));
            clip_chip(ui, ctx, state, rect, (&clip, &keys, keys_w(fit)), now_secs);
            let recorder_rect = source_rect.union(rect);
            let rect = at(rect.right() + 6.0, rec_w(ui, &rec));
            rec_chip(ui, state, rect, &rec, now_secs);

            let mut x = right - CHIP_H;
            avatar_button(ui, ctx, state, at(x, CHIP_H), now_secs);
            x -= 6.0 + CHIP_H;
            events_button(ui, ctx, state, at(x, CHIP_H));
            x -= 9.0;
            ui.painter()
                .vline(x, cy - 8.0..=cy + 8.0, Stroke::new(1.0_f32, track()));
            x -= 8.0;
            let settings_gear = Rect::from_center_size(
                Pos2::new(RAIL_W * 0.5, ctx.screen_rect().bottom() - 32.0),
                Vec2::splat(40.0),
            );
            let nav = Rect::from_min_size(Pos2::new(9.0, TOP_H + 12.0), Vec2::new(40.0, 178.0));
            ctx.data_mut(|d| {
                d.insert_temp(Id::new("v1_tour_targets"), [recorder_rect, nav, settings_gear]);
            });

            if !open_search {
                let rect = at(x - CHIP_H, CHIP_H);
                let hit = chip(ui, rect, search_id.with("button"), tr_ui("Search clips or games"), false);
                icon_at(ui, rect.center(), 15.0, Icon::Search, ink());
                if hit.clicked() {
                    ctx.data_mut(|d| d.insert_temp(search_id.with("open"), true));
                    ctx.memory_mut(|m| m.request_focus(search_id));
                }
                tip(hit.resp, tr_ui("Search clips or games"), "Ctrl+F");
            } else {
                let w = SEARCH_W.min(x - rect.right() - 12.0).max(90.0);
                let before = state.search_query.clone();
                let hint = tr_ui("Search clips or games");
                search_field(ui, at(x - w, w), search_id, &mut state.search_query, hint, 9.0, glass(surface_2()));
                search_typed(ctx, state, &before);
                if asked && !ctx.memory(|m| m.has_focus(search_id)) {
                    ctx.data_mut(|d| d.remove::<bool>(search_id.with("open")));
                }
            }
        });
}

pub fn paint_logo(ui: &Ui, state: &RewindUiState, rect: Rect, radius: f32) {
    let Some(tex) = &state.app_icon_texture else {
        return;
    };
    let uv = Rect::from_min_max(Pos2::new(0.095, 0.095), Pos2::new(0.905, 0.905));
    picture(ui, tex.id(), rect, radius, uv, Color32::WHITE);
    let edge = Stroke::new(1.0_f32, accent().main.gamma_multiply(0.6));
    ui.painter()
        .rect_stroke(rect.shrink(0.5), Rounding::same(radius), edge);
}

fn back_forward(ui: &Ui, ctx: &egui::Context, state: &mut RewindUiState, rect: Rect) {
    ui.painter()
        .rect_filled(rect, Rounding::same(9.0), glass(surface_2()));
    ui.painter().vline(
        rect.center().x,
        rect.center().y - 8.0..=rect.center().y + 8.0,
        Stroke::new(1.0_f32, track()),
    );
    let clip_open = state.selected_clip_id.is_some();
    for (i, (icon, name, can)) in [
        (Icon::Back, "Back", clip_open || state.can_go_back()),
        (Icon::Forward, "Forward", !clip_open && state.can_go_forward()),
    ]
    .into_iter()
    .enumerate()
    {
        let half = Rect::from_min_size(
            rect.min + Vec2::new(rect.width() * 0.5 * i as f32, 0.0),
            Vec2::new(rect.width() * 0.5, rect.height()),
        );
        let hit = click(ui, half, Id::new(("v2_history", name)), tr_ui(name), can);
        let (l, r) = if i == 0 { (9.0, 0.0) } else { (0.0, 9.0) };
        let round = Rounding { nw: l, sw: l, ne: r, se: r };
        ui.painter()
            .rect_filled(half, round, hit.fill(Color32::TRANSPARENT));
        icon_at(ui, half.center(), 15.0, icon, if can { ink() } else { ink().gamma_multiply(0.35) });
        if hit.clicked() {
            match (clip_open, i) {
                (true, _) => clip::leave(ctx, state, clip::Leave::Close(None)),
                (_, 0) => state.go_back(),
                _ => state.go_forward(),
            }
        }
        tip(hit.resp, tr_ui(name), "");
    }
}

fn clip_chip(
    ui: &Ui,
    ctx: &egui::Context,
    state: &mut RewindUiState,
    rect: Rect,
    (label, keys, keys_w): (&str, &str, f32),
    now_secs: f64,
) {
    let id = Id::new("v2_clip");
    let open = popup_open(ctx, id);
    let cy = rect.center().y;
    ui.painter()
        .rect_filled(rect, Rounding::same(9.0), glass(surface_2()));
    let split = rect.right() - 28.0;
    let main = Rect::from_min_max(rect.min, Pos2::new(split, rect.bottom()));
    let more = Rect::from_min_max(Pos2::new(split, rect.top()), rect.max);
    let hit = click(ui, main, id.with("save"), tr_ui("Save Clip"), true);
    let round = Rounding { nw: 9.0, sw: 9.0, ne: 0.0, se: 0.0 };
    ui.painter()
        .rect_filled(main, round, hit.fill(Color32::TRANSPARENT));
    if keys_w > 5.0 {
        let cap = Rect::from_min_size(Pos2::new(rect.left() + 5.0, cy - 10.0), Vec2::new(keys_w - 8.0, 20.0));
        ui.painter().rect_filled(cap, Rounding::same(6.0), track());
        ui.painter()
            .text(cap.center(), egui::Align2::CENTER_CENTER, keys, micro_font(), ink());
    }
    text_left(ui, rect.left() + keys_w + 5.0, cy, label, label_font(), ink());
    if hit.clicked() {
        state.dispatch_ipc(IpcRequest::SaveClipNow, now_secs);
    }
    tip(hit.resp, tr_ui("Save Clip"), tr_ui("Save the last minute of gameplay right away"));
    ui.painter()
        .vline(split, cy - 8.0..=cy + 8.0, Stroke::new(1.0_f32, track()));
    let hit = click(ui, more, id, tr_ui("Clip length"), true);
    let round = Rounding { nw: 0.0, sw: 0.0, ne: 9.0, se: 9.0 };
    let fill = if open { open_fill() } else { hit.fill(Color32::TRANSPARENT) };
    ui.painter().rect_filled(more, round, fill);
    chevron(ui, more.center(), id);
    toggle_popup(ui, id, &hit);
    tip(hit.resp, tr_ui("Clip length"), "");
    panels::clip_length_menu(ctx, state, id, rect, now_secs);
}

fn source_menu(ctx: &egui::Context, state: &mut RewindUiState, id: Id, anchor: Rect, now_secs: f64) {
    let shown = popup(ctx, id, anchor, 300.0, false, false, |ui| {
        for s in switches(state) {
            let push_to_talk = s.name == "Mic"
                && s.on
                && state.snapshot.config.mic_input_mode == rewind::config::MicInputMode::PushToTalk;
            let live = if state.snapshot.mic_ptt_active { "PTT Live" } else { "Mic PTT" };
            let detail = push_to_talk.then(|| tr_ui(live));
            let row = switch_row(ui, id.with(s.name), Some(s.icon), tr_ui(s.name), detail, s.on);
            if row {
                flip(state, s.name, s.on, now_secs);
            }
        }
        line(ui, 6.0);
        quality_rows(ui, ctx, state, id, now_secs);
        line(ui, 6.0);
        menu_note(ui, tr_ui("Capture source"));
        let desktop = state
            .snapshot
            .manual_source
            .as_deref()
            .is_some_and(|m| m.eq_ignore_ascii_case("Desktop"));
        let row = |label: &str, detail: &str| Opt {
            label: tr_ui(label).to_owned(),
            detail: Some(tr_ui(detail).to_owned()),
            enabled: true,
        };
        let auto = row("Auto (Active Game)", "Follows the game you play");
        if menu_option(ui, id.with("auto"), &auto, !desktop) && desktop {
            state.dispatch_ipc(IpcRequest::SetCaptureSource(None), now_secs);
            set_popup(ctx, id, false);
        }
        ui.add_space(3.0);
        let screen = row("Desktop (DXGI / WGC)", "Capture primary monitor");
        if menu_option(ui, id.with("desktop"), &screen, desktop) && !desktop {
            state.dispatch_ipc(IpcRequest::SetCaptureSource(Some("Desktop".into())), now_secs);
        }
        if desktop {
            state.ensure_recorder_monitors(ctx, now_secs);
            if state.recorder_monitors.len() > 1 {
                ui.add_space(8.0);
                panels::monitor_picker(ui, state, id, now_secs);
            }
        }
        line(ui, 6.0);
        let on = state.snapshot.config.auto_switch_to_game;
        let hint = tr_ui("Switch from Desktop on launch");
        if switch_row(ui, id.with("switch"), None, tr_ui("Auto-Switch to Game"), Some(hint), on) {
            state.snapshot.config.auto_switch_to_game = !on;
            state.push_config_update(now_secs);
        }
    });
    if shown.is_none() {
        set_popup(ctx, id.with("quality_open"), false);
    }
    if shown.is_none() && !state.recorder_monitor_thumbs.is_empty() {
        state.recorder_monitor_thumbs = Vec::new();
        state.recorder_monitors = Vec::new();
    }
}

fn switch_row(ui: &mut Ui, id: Id, icon: Option<Icon>, label: &str, hint: Option<&str>, on: bool) -> bool {
    let h = if hint.is_some() { 46.0 } else { 38.0 };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
    let cy = rect.center().y;
    let mut x = rect.left() + 12.0;
    if let Some(icon) = icon {
        icon_at(ui, Pos2::new(x + 9.0, cy), 17.0, icon, ink_muted());
        x += 30.0;
    }
    let room = rect.right() - 60.0 - x;
    let name_y = if hint.is_some() { cy - 9.0 } else { cy };
    text_fit(ui, x, name_y, label, body_font(), ink(), room);
    if let Some(hint) = hint {
        text_fit(ui, x, cy + 9.5, hint, caption_font(), ink_muted(), room);
    }
    let switch = Rect::from_center_size(Pos2::new(rect.right() - 30.0, cy), Vec2::new(44.0, 26.0));
    toggle_at(ui, switch, id, label, on, true)
}

fn quality_rows(ui: &mut Ui, ctx: &egui::Context, state: &mut RewindUiState, id: Id, now_secs: f64) {
    let open_id = id.with("quality_open");
    let mut open = popup_open(ctx, open_id);
    let quality = quality_label(&state.snapshot.config);
    let label = tr_ui("Quality");
    let (rect, hit) = menu_row(ui, id.with("quality"), &format!("{label}: {quality}"), true, 38.0, false);
    let cy = rect.center().y;
    icon_at(ui, Pos2::new(rect.left() + 21.0, cy), 17.0, Icon::Capture, ink_muted());
    text_left(ui, rect.left() + 42.0, cy, label, body_font(), ink());
    text_right(ui, rect.right() - 32.0, cy, &quality, label_font(), ink_muted());
    chevron(ui, Pos2::new(rect.right() - 16.0, cy), open_id);
    if hit.clicked() {
        open = !open;
        set_popup(ctx, open_id, open);
    }
    if !open {
        return;
    }
    let mut changed = false;
    menu_note(ui, tr_ui("Resolution"));
    for (res, opt) in settings::resolution_choices() {
        let selected = state.snapshot.config.resolution == res;
        if menu_option(ui, id.with(res.label()), &opt, selected) && !selected {
            settings::set_resolution(state, res);
            changed = true;
        }
    }
    menu_note(ui, tr_ui("Frame rate"));
    let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::hover());
    let choices = settings::frame_rate_choices(state);
    let n = choices.len().max(1) as f32;
    let w = (row.width() - 24.0 - 6.0 * (n - 1.0)) / n;
    for (i, (fps, enabled)) in choices.into_iter().enumerate() {
        let rect = Rect::from_min_size(
            Pos2::new(row.left() + 12.0 + i as f32 * (w + 6.0), row.top()),
            Vec2::new(w, 30.0),
        );
        let label = fps.compact_label();
        let look = if state.snapshot.config.fps == fps { Look::Primary } else { Look::OnCard };
        if button_at(ui, rect, id.with(label), look, NO_ICON, label, enabled).clicked() {
            settings::set_frame_rate(state, fps);
            changed = true;
        }
    }
    ui.add_space(8.0);
    let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::hover());
    let more = tr_ui("More Capture Settings");
    if button_at(ui, row, id.with("more"), Look::OnCard, NO_ICON, more, true).clicked() {
        set_popup(ctx, id, false);
        panels::open_settings(ctx, state, SettingsCategory::Capture);
    }
    if changed {
        state.push_config_update(now_secs);
    }
}

fn events_button(ui: &Ui, ctx: &egui::Context, state: &mut RewindUiState, rect: Rect) {
    let id = Id::new("v2_events");
    let open = popup_open(ctx, id);
    let hit = chip(ui, rect, id, tr_ui("Recent Events"), open);
    icon_at(ui, rect.center(), 16.0, Icon::Bell, ink());
    let update = matches!(state.update_status, UpdateStatus::Available(_) | UpdateStatus::Error(..));
    if update {
        ui.painter().circle(
            rect.right_top() + Vec2::new(-7.0, 7.0),
            4.0,
            accent().main,
            Stroke::new(1.5_f32, SHELL),
        );
    }
    toggle_popup(ui, id, &hit);
    if !open {
        let (title, detail) = if update {
            ("New update available", "Click to see what changed")
        } else {
            ("Recent Events", "See what was saved")
        };
        tip(hit.resp, tr_ui(title), tr_ui(detail));
    }
    popup(ctx, id, rect, 300.0, true, false, |ui| {
        if update {
            let text = panels::update_text(&state.update_status);
            let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::hover());
            if button_at(ui, row.shrink2(Vec2::new(4.0, 4.0)), id.with("update"), Look::Primary, NO_ICON, &text, true).clicked() {
                set_popup(ctx, id, false);
                panels::open_settings(ctx, state, SettingsCategory::Updates);
            }
        }
        menu_note(ui, tr_ui("Recent Events"));
        if state.snapshot.recent_events.is_empty() {
            let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::hover());
            text_left(ui, row.left() + 12.0, row.center().y, tr_ui("Nothing has happened yet"), label_font(), ink());
        }
        for event in state.snapshot.recent_events.iter().take(5) {
            let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 46.0), Sense::hover());
            let cy = row.center().y;
            let mark = Rect::from_center_size(Pos2::new(row.left() + 28.0, cy), Vec2::splat(32.0));
            ui.painter()
                .rect_filled(mark, Rounding::same(10.0), surface_2());
            icon_at(ui, mark.center(), 15.0, Icon::Scissors, ink_muted());
            let x = mark.right() + 11.0;
            let room = row.right() - 12.0 - x;
            text_fit(ui, x, cy - 8.5, &tr_message(&event.message), label_font(), ink(), room);
            let age = RewindUiState::format_relative_unix(event.unix_secs);
            text_fit(ui, x, cy + 9.0, &translated_age(&age), caption_font(), ink_muted(), room);
        }
        ui.add_space(6.0);
        let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::hover());
        let label = tr_ui("View Library");
        if button_at(ui, row, id.with("library"), Look::OnCard, NO_ICON, label, true).clicked() {
            set_popup(ctx, id, false);
            state.filter_pill = FilterPill::AllClips;
            go_to(ctx, state, NavTab::AllClips);
        }
    });
}

pub fn profile_name(state: &RewindUiState) -> String {
    let name = state.snapshot.config.profile_name.trim();
    if name.is_empty() {
        std::env::var("USERNAME").unwrap_or_else(|_| tr_ui("Player").to_owned())
    } else {
        name.to_owned()
    }
}

fn avatar(ui: &Ui, state: &RewindUiState, rect: Rect, name: &str) {
    if let Some(tex) = &state.profile_avatar_texture {
        let uv = medal_cover_uv(tex.size_vec2(), rect.size());
        picture(ui, tex.id(), rect, rect.width() * 0.5, uv, Color32::WHITE);
        return;
    }
    let a = accent();
    ui.painter()
        .circle_filled(rect.center(), rect.width() * 0.5, a.button);
    let initial: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        initial,
        font(rect.width() * 0.42, Weight::SemiBold),
        a.on_button,
    );
}

fn avatar_button(ui: &Ui, ctx: &egui::Context, state: &mut RewindUiState, rect: Rect, now_secs: f64) {
    let id = Id::new("v2_profile");
    let open = popup_open(ctx, id);
    let name = profile_name(state);
    let hit = click(ui, rect, id, &name, true);
    avatar(ui, state, rect, &name);
    let ring = if open { 1.0 } else { hit.hover * 0.5 };
    ui.painter().circle_stroke(
        rect.center(),
        rect.width() * 0.5 + 1.0,
        Stroke::new(2.0_f32, ink().gamma_multiply(ring)),
    );
    toggle_popup(ui, id, &hit);
    popup(ctx, id, rect, 250.0, true, false, |ui| {
        let (head, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 54.0), Sense::hover());
        ui.painter()
            .rect_filled(head, Rounding::same(10.0), surface_2());
        let cy = head.center().y;
        let face = Rect::from_center_size(Pos2::new(head.left() + 28.0, cy), Vec2::splat(34.0));
        avatar(ui, state, face, &name);
        let x = face.right() + 11.0;
        let room = head.right() - 10.0 - x;
        text_fit(ui, x, cy - 9.0, &name, font(13.5, Weight::SemiBold), ink(), room);
        let detail = format!(
            "{} • {:.1} MB",
            state.snapshot.hardware.encoder_backend, state.snapshot.daemon_ram_mb
        );
        text_fit(ui, x, cy + 9.5, &detail, caption_font(), ink_muted(), room);
        ui.add_space(6.0);
        let row = |ui: &mut Ui, icon, label: &str| {
            library::icon_row(ui, id.with(label), icon, tr_ui(label), ink(), false)
                .1
                .clicked()
        };
        let mut open_page = None;
        if row(ui, Icon::Edit, "Edit Profile") {
            open_page = Some(SettingsCategory::Personalization);
        }
        if row(ui, Icon::Storage, "Manage Storage") {
            open_page = Some(SettingsCategory::Storage);
        }
        if row(ui, Icon::Settings, "Recorder Settings") {
            open_page = Some(SettingsCategory::Capture);
        }
        line(ui, 5.0);
        if row(ui, Icon::Folder, "Rescan Clips Folder") {
            state.dispatch_ipc(IpcRequest::SyncLibrary, now_secs);
            set_popup(ctx, id, false);
        }
        if let Some(page) = open_page {
            set_popup(ctx, id, false);
            panels::open_settings(ctx, state, page);
        }
    });
}

pub fn render_rail(ctx: &egui::Context, state: &mut RewindUiState, blocked: bool) {
    egui::SidePanel::left("v2_rail")
        .exact_width(RAIL_W)
        .resizable(false)
        .frame(egui::Frame::none())
        .show_separator_line(false)
        .show(ctx, |ui| {
            if blocked {
                ui.disable();
            }
            let bar = ui.max_rect();
            let mark = ui.painter().add(Shape::Noop);
            let line = ui.painter().add(Shape::Noop);
            let cx = bar.left() + RAIL_W * 0.5;
            let item = |cy: f32| Rect::from_center_size(Pos2::new(cx, cy), Vec2::splat(40.0));
            let mut places: Vec<(NavTab, Icon, &str, Rect)> = [
                (NavTab::Home, Icon::Home, "Home"),
                (NavTab::AllClips, Icon::Library, "All Clips"),
                (NavTab::Favorites, Icon::Star, "Favorites"),
                (NavTab::Folders, Icon::Folder, "Game Folders"),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (tab, icon, name))| (tab, icon, name, item(bar.top() + 32.0 + 46.0 * i as f32)))
            .collect();
            places.push((NavTab::Settings, Icon::Settings, "Settings", item(bar.bottom() - 32.0)));
            for (tab, icon, name, rect) in places {
                let id = Id::new(("v2_rail", name));
                let hit = click(ui, rect, id, tr_ui(name), true);
                let selected = state.active_tab == tab;
                if selected {
                    let at = motion::glide(ui, Id::new("v2_rail_mark"), name, rect);
                    ui.painter().set(
                        mark,
                        egui::epaint::RectShape::filled(at, Rounding::same(12.5), glass(surface_2())),
                    );
                    let edge = Rect::from_center_size(
                        Pos2::new(bar.left() + 1.25, at.center().y),
                        Vec2::new(2.5, 20.0),
                    );
                    let round = Rounding { nw: 0.0, sw: 0.0, ne: 2.0, se: 2.0 };
                    ui.painter()
                        .set(line, egui::epaint::RectShape::filled(edge, round, accent().main));
                }
                ui.painter()
                    .rect_filled(rect, Rounding::same(12.5), hit.fill(Color32::TRANSPARENT));
                let on = ctx.animate_bool_with_time(id.with("selected"), selected, HOVER_SECS);
                icon_at(ui, rect.center(), 20.0, icon, lerp_color(hit.muted_to_ink(), accent().main, on));
                if tab == NavTab::AllClips && !state.snapshot.clips.is_empty() {
                    count_badge(ui, rect, state.snapshot.clips.len());
                }
                if hit.clicked() {
                    if tab == NavTab::AllClips || tab == NavTab::Favorites {
                        library::set_filter(state, FilterPill::AllClips);
                    }
                    go_to(ctx, state, tab);
                }
                rail_tip(hit.resp, tr_ui(name));
            }
            if bar.height() > 330.0 {
                storage(ui, state, Pos2::new(cx, bar.bottom() - 104.0));
            }
        });
}

fn rail_tip(resp: Response, name: &str) {
    let beside = resp.rect.right_center() + Vec2::new(10.0, -14.0);
    if resp.hovered() || resp.has_focus() {
        egui::show_tooltip_at(
            &resp.ctx,
            resp.layer_id,
            resp.id.with("tip"),
            beside,
            |ui| ui.label(RichText::new(name).font(caption_font()).color(ink())),
        );
    }
}

fn count_badge(ui: &Ui, rect: Rect, count: usize) {
    let text = if count > 999 { "999+".to_owned() } else { count.to_string() };
    let a = accent();
    let w = (text_w(ui, &text, font(9.5, Weight::SemiBold)) + 9.0).max(16.0);
    let badge = Rect::from_center_size(rect.right_top() + Vec2::new(-5.0, 6.0), Vec2::new(w, 15.0));
    ui.painter().rect(
        badge,
        Rounding::same(7.5),
        a.button,
        Stroke::new(1.5_f32, SHELL),
    );
    ui.painter().text(
        badge.center(),
        egui::Align2::CENTER_CENTER,
        text,
        font(9.5, Weight::SemiBold),
        a.on_button,
    );
}

fn storage(ui: &mut Ui, state: &mut RewindUiState, center: Pos2) {
    let used = state.used_storage_gb();
    let limit = state.snapshot.config.max_storage_gb;
    let rect = Rect::from_center_size(center + Vec2::new(0.0, 12.0), Vec2::new(46.0, 62.0));
    let hit = click(ui, rect, Id::new("v1_storage"), tr_ui("Storage"), true);
    storage_circle(ui, center, 9.5, used, limit);
    let color = lerp_color(ink(), accent().text, hit.hover);
    let line = |dy: f32, text: String, color: Color32, weight: Weight| {
        ui.painter().text(
            center + Vec2::new(0.0, dy),
            egui::Align2::CENTER_CENTER,
            text,
            font(10.5, weight),
            color,
        );
    };
    let short = if used >= 10.0 { format!("{used:.0} GB") } else { storage_text(used) };
    line(20.0, short, color, Weight::SemiBold);
    if limit > 0 {
        line(33.0, format!("{limit} GB"), ink_muted(), Weight::Regular);
    }
    let clicked = hit.clicked();
    storage_tip(hit.resp, state, used, limit);
    if clicked {
        panels::open_settings(ui.ctx(), state, SettingsCategory::Storage);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rail_icon_shows_one_label() {
        let ctx = egui::Context::default();
        for _ in 0..3 {
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let rect = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::splat(40.0));
                    let resp = ui.interact(rect, Id::new("icon"), Sense::click());
                    resp.request_focus();
                    rail_tip(resp, "Home");
                });
            });
        }
        let labels = ctx.memory(|m| {
            let layers = m.areas().visible_layer_ids();
            layers.iter().filter(|l| l.order == Order::Tooltip).count()
        });
        assert_eq!(labels, 1);
    }
}
