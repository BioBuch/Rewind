use super::*;
use rewind::transcoder::{ExportPresetKind, MAX_ENCODE_DURATION_SECS};

pub struct RecorderStatus {
    pub title: String,
    pub detail: String,
    pub dot: Color32,
    pub game: Option<String>,
}

pub fn recorder_status(state: &RewindUiState) -> RecorderStatus {
    let snap = &state.snapshot;
    let game = snap.active_game.clone().or_else(|| snap.manual_source.clone());
    let text = |s: &str| tr_ui(s).to_owned();
    if state.restarting_from_pid.is_some() || !state.daemon_connected {
        RecorderStatus {
            title: text("Starting recorder"),
            detail: text("This takes a few seconds"),
            dot: ink_muted(),
            game: None,
        }
    } else if snap.recording_active {
        let t = snap.recording_elapsed_secs;
        RecorderStatus {
            title: snap
                .recording_target_name
                .clone()
                .or_else(|| game.clone())
                .unwrap_or_else(|| text("Recording")),
            detail: format!("{} {}:{:02}", tr_ui("Recording"), t / 60, t % 60),
            dot: danger(),
            game,
        }
    } else if !snap.replay_on {
        RecorderStatus {
            title: text("Recorder is off"),
            detail: text("Turn it on to save clips"),
            dot: recorder_off(),
            game: None,
        }
    } else if let Some(name) = game {
        RecorderStatus {
            title: name.clone(),
            detail: text("Ready to clip"),
            dot: success(),
            game: Some(name),
        }
    } else {
        RecorderStatus {
            title: text("Waiting for game"),
            detail: text("Open a game to start"),
            dot: ink_muted(),
            game: None,
        }
    }
}

pub fn recorder_button(ui: &mut Ui, state: &mut RewindUiState, x: f32, cy: f32, now_secs: f64) -> f32 {
    let id = Id::new("v1_recorder");
    let status = recorder_status(state);
    let title = fit_text_width(ui.painter(), &status.title, label_font(), 170.0);
    let w = text_w(ui, &title, label_font());
    let rect = Rect::from_min_size(Pos2::new(x, cy - 19.0), Vec2::new(w + 94.0, 38.0));
    let hit = click(ui, rect, id, &title, true);
    let open = popup_open(ui.ctx(), id);
    let fill = if open { glass(surface_3()) } else { hit.fill(glass(surface_1())) };
    ui.painter().rect_filled(rect, Rounding::same(19.0), fill);
    ui.painter()
        .circle_filled(Pos2::new(rect.left() + 18.0, cy), 4.0, status.dot);
    icon_at(
        ui,
        Pos2::new(rect.left() + 40.0, cy),
        18.0,
        Icon::Games,
        if status.game.is_some() { ink() } else { ink_muted() },
    );
    text_left(ui, rect.left() + 58.0, cy, &title, label_font(), ink());
    chevron(ui, Pos2::new(rect.right() - 20.5, cy), id);
    if hit.clicked() {
        set_popup(ui.ctx(), id, !open);
    }
    let shown = popup(
        ui.ctx(),
        id,
        rect.translate(Vec2::new(-4.0, 0.0)),
        380.0,
        false,
        true,
        |ui| recorder_panel(ui, state, id, now_secs),
    );
    if shown.is_none() && !state.recorder_monitor_thumbs.is_empty() {
        state.recorder_monitor_thumbs = Vec::new();
        state.recorder_monitors = Vec::new();
    }
    rect.right()
}

fn panel_row(ui: &mut Ui, id: Id, icon: Icon, name: &str) -> (Rect, Hit) {
    panel_row_active(ui, id, icon, name, false)
}

fn panel_row_active(ui: &mut Ui, id: Id, icon: Icon, name: &str, active: bool) -> (Rect, Hit) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::hover());
    let hit = click(ui, rect, id.with(name), tr_ui(name), true);
    let bg = if active {
        surface_3()
    } else {
        hit.fill(Color32::TRANSPARENT)
    };
    ui.painter().rect_filled(
        rect.expand2(Vec2::new(8.0, 0.0)),
        Rounding::same(10.0),
        bg,
    );
    let cy = rect.center().y;
    icon_at(
        ui,
        Pos2::new(rect.left() + 9.0, cy),
        18.0,
        icon,
        if active { ink() } else { ink_muted() },
    );
    text_left(ui, rect.left() + 30.0, cy, tr_ui(name), body_font(), ink());
    ui.add_space(6.0);
    (rect, hit)
}

fn row_value(ui: &Ui, rect: Rect, name: &str, value: &str) {
    let left = rect.left() + 42.0 + text_w(ui, tr_ui(name), body_font());
    let value = fit_text_width(ui.painter(), value, label_font(), rect.right() - 26.0 - left);
    text_right(ui, rect.right() - 26.0, rect.center().y, &value, label_font(), ink_muted());
}

fn link_row(ui: &mut Ui, id: Id, icon: Icon, name: &str, value: &str) -> bool {
    let (rect, hit) = panel_row(ui, id, icon, name);
    row_value(ui, rect, name, value);
    let c = Pos2::new(rect.right() - 7.0, rect.center().y);
    icon_at(ui, c, 13.0, Icon::ChevronRight, ink_muted());
    hit.clicked()
}

pub(super) fn submenu_row(
    ui: &mut Ui,
    parent_id: Id,
    sub_id: Id,
    icon: Icon,
    name: &str,
    value: &str,
    panel: bool,
) -> (Rect, bool) {
    let active = flyout_is_open(ui.ctx(), parent_id, sub_id);
    let chevron_icon = if flyout_flipped(ui.ctx(), parent_id, sub_id) {
        Icon::ChevronLeft
    } else {
        Icon::ChevronRight
    };
    let (rect, hit) = if panel {
        let (rect, hit) = panel_row_active(ui, parent_id, icon, name, active);
        row_value(ui, rect, name, value);
        let c = Pos2::new(rect.right() - 7.0, rect.center().y);
        icon_at(
            ui,
            c,
            13.0,
            chevron_icon,
            if active { ink() } else { ink_muted() },
        );
        (rect, hit)
    } else {
        let (rect, hit) = menu_row(ui, parent_id.with(name), tr_ui(name), true, 38.0, false);
        if active {
            ui.painter()
                .rect_filled(rect, Rounding::same(10.0), surface_3());
        }
        let cy = rect.center().y;
        icon_at(
            ui,
            Pos2::new(rect.left() + 21.0, cy),
            17.0,
            icon,
            if active { ink() } else { ink_muted() },
        );
        text_left(ui, rect.left() + 42.0, cy, tr_ui(name), body_font(), ink());
        let left = rect.left() + 52.0 + text_w(ui, tr_ui(name), body_font());
        let shown = fit_text_width(ui.painter(), value, label_font(), rect.right() - 32.0 - left);
        text_right(ui, rect.right() - 32.0, cy, &shown, label_font(), ink_muted());
        icon_at(
            ui,
            Pos2::new(rect.right() - 16.0, cy),
            13.0,
            chevron_icon,
            if active { ink() } else { ink_muted() },
        );
        (rect, hit)
    };
    let open = flyout_trigger(
        ui.ctx(),
        parent_id,
        sub_id,
        rect,
        hit.clicked(),
        hit.resp.hovered(),
        hit.resp.has_focus(),
    );
    (rect, open)
}

fn flyout_switch_row(
    ui: &mut Ui,
    nav: &mut FlyoutNav,
    id: Id,
    label: &str,
    hint: Option<&str>,
    on: bool,
) -> bool {
    let (focused, activate, scroll_to) = nav.next_slot();
    let h = if hint.is_some() { 48.0 } else { 38.0 };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
    if scroll_to {
        ui.scroll_to_rect(rect, None);
    }
    if focused {
        ui.painter()
            .rect_filled(rect, Rounding::same(10.0), surface_3().gamma_multiply(0.7));
        ui.painter().rect_stroke(
            rect.shrink(0.5),
            Rounding::same(10.0),
            Stroke::new(1.0_f32, accent().main.gamma_multiply(0.75)),
        );
    }
    let cy = rect.center().y;
    let x = rect.left() + 12.0;
    let room = rect.right() - 62.0 - x;
    let name_y = if hint.is_some() { cy - 9.0 } else { cy };
    text_fit(ui, x, name_y, label, body_font(), ink(), room);
    if let Some(hint) = hint {
        text_fit(ui, x, cy + 9.5, hint, caption_font(), ink_muted(), room);
    }
    let switch = Rect::from_center_size(Pos2::new(rect.right() - 30.0, cy), Vec2::new(44.0, 26.0));
    toggle_at(ui, switch, id, label, on, true) || activate
}

fn flyout_link_row(ui: &mut Ui, nav: &mut FlyoutNav, id: Id, label: &str) -> bool {
    let (focused, activate, scroll_to) = nav.next_slot();
    let (rect, hit) = menu_row(ui, id, label, true, 38.0, false);
    if scroll_to {
        ui.scroll_to_rect(rect, None);
    }
    if focused {
        ui.painter()
            .rect_filled(rect, Rounding::same(10.0), surface_3().gamma_multiply(0.7));
        ui.painter().rect_stroke(
            rect.shrink(0.5),
            Rounding::same(10.0),
            Stroke::new(1.0_f32, accent().main.gamma_multiply(0.75)),
        );
    }
    let cy = rect.center().y;
    text_left(ui, rect.left() + 12.0, cy, label, label_font(), ink());
    icon_at(ui, Pos2::new(rect.right() - 18.5, cy), 13.0, Icon::ChevronRight, ink_muted());
    hit.clicked() || activate
}

pub(super) fn show_clip_length_flyout(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    parent_id: Id,
    sub_id: Id,
    row_rect: Rect,
    now_secs: f64,
) {
    flyout_submenu(ctx, parent_id, sub_id, row_rect, 240.0, |ui, nav| {
        menu_note(ui, tr_ui("Save the last"));
        for length in rewind::config::ClipLength::ALL {
            let label = length.settings_label();
            let selected = length == state.snapshot.config.clip_length;
            if flyout_pick(ui, nav, sub_id.with(label), tr_ui(label), selected) {
                state.snapshot.config.clip_length = length;
                state.push_config_update(now_secs);
                flyout_dismiss(ctx, parent_id, Some(sub_id));
            }
        }
        line(ui, 4.0);
        if flyout_link_row(ui, nav, sub_id.with("settings"), tr_ui("Clipping settings")) {
            flyout_close(ctx, parent_id);
            set_popup(ctx, parent_id, false);
            open_settings(ctx, state, SettingsCategory::Clipping);
        }
    });
}

pub(super) fn show_capture_source_flyout(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    parent_id: Id,
    sub_id: Id,
    row_rect: Rect,
    now_secs: f64,
) {
    let desktop = state
        .snapshot
        .manual_source
        .as_deref()
        .is_some_and(|m| m.eq_ignore_ascii_case("Desktop"));
    flyout_submenu(ctx, parent_id, sub_id, row_rect, 286.0, |ui, nav| {
        let auto = Opt {
            label: tr_ui("Auto (Active Game)").to_owned(),
            detail: Some(tr_ui("Follows the game you play").to_owned()),
            enabled: true,
        };
        if flyout_option(ui, nav, sub_id.with("auto"), &auto, !desktop) {
            if desktop {
                state.dispatch_ipc(IpcRequest::SetCaptureSource(None), now_secs);
            }
            flyout_dismiss(ctx, parent_id, Some(sub_id));
        }
        ui.add_space(3.0);
        let screen = Opt {
            label: tr_ui("Desktop (DXGI / WGC)").to_owned(),
            detail: Some(tr_ui("Capture primary monitor").to_owned()),
            enabled: true,
        };
        if flyout_option(ui, nav, sub_id.with("desktop"), &screen, desktop) {
            if !desktop {
                state.dispatch_ipc(IpcRequest::SetCaptureSource(Some("Desktop".to_owned())), now_secs);
            }
            flyout_dismiss(ctx, parent_id, Some(sub_id));
        }
        line(ui, 6.0);
        let on = state.snapshot.config.auto_switch_to_game;
        if flyout_switch_row(
            ui,
            nav,
            sub_id.with("auto_switch"),
            tr_ui("Auto-Switch to Game"),
            Some(tr_ui("Switch from Desktop on launch")),
            on,
        ) {
            state.snapshot.config.auto_switch_to_game = !on;
            state.push_config_update(now_secs);
        }
    });
}

pub(super) fn show_quality_flyout(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    parent_id: Id,
    sub_id: Id,
    row_rect: Rect,
    now_secs: f64,
) {
    flyout_submenu(ctx, parent_id, sub_id, row_rect, 286.0, |ui, nav| {
        menu_note(ui, tr_ui("Resolution"));
        for (res, opt) in settings::resolution_choices() {
            let selected = state.snapshot.config.resolution == res;
            if flyout_option(ui, nav, sub_id.with(res.label()), &opt, selected) {
                if !selected {
                    settings::set_resolution(state, res);
                    state.push_config_update(now_secs);
                }
                flyout_dismiss(ctx, parent_id, Some(sub_id));
            }
        }
        line(ui, 6.0);
        menu_note(ui, tr_ui("Frame rate"));
        let current_fps = state.snapshot.config.effective_fps();
        for (fps, enabled) in settings::frame_rate_choices(ctx, state) {
            let selected = current_fps == fps.as_u32();
            let opt = Opt {
                label: fps.compact_label().to_owned(),
                detail: None,
                enabled,
            };
            if flyout_option(ui, nav, sub_id.with(fps.compact_label()), &opt, selected) {
                if !selected {
                    settings::set_frame_rate(state, fps);
                    state.push_config_update(now_secs);
                } else if state.snapshot.encoder_fps.is_some() {
                    state.retry_encoder_fps(now_secs);
                }
                flyout_dismiss(ctx, parent_id, Some(sub_id));
            }
        }
        if let Some(custom) = state.snapshot.config.custom_fps {
            let opt = Opt {
                label: format!("{custom}fps"),
                detail: None,
                enabled: true,
            };
            if flyout_option(ui, nav, sub_id.with("custom_active"), &opt, true) {
                if state.snapshot.encoder_fps.is_some() {
                    state.retry_encoder_fps(now_secs);
                }
                flyout_dismiss(ctx, parent_id, Some(sub_id));
            }
        }
        if flyout_link_row(ui, nav, sub_id.with("custom_fps"), tr_ui("Custom...")) {
            flyout_close(ctx, parent_id);
            set_popup(ctx, parent_id, false);
            settings::open_custom_fps_editor(ctx, current_fps);
            open_settings(ctx, state, SettingsCategory::Capture);
        }
        let budget = state
            .snapshot
            .hardware
            .encode_budget_for(state.snapshot.config.codec);
        let h264_warn = state.snapshot.config.h264_fps_blocked() && budget > 0;
        let over_budget = budget > 0 && !state.snapshot.config.fits_encode_budget(budget);
        if h264_warn || over_budget {
            ui.add_space(6.0);
            let warn = if h264_warn {
                "H.264 120fps may drop frames on this GPU; HEVC/AV1 recommended"
            } else {
                "Selected preset exceeds measured GPU budget; may drop frames"
            };
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(tr_ui(warn))
                            .font(caption_font())
                            .color(Color32::from_rgb(245, 190, 90)),
                    )
                    .wrap(),
                );
            });
        }
        line(ui, 6.0);
        if flyout_link_row(ui, nav, sub_id.with("more"), tr_ui("More Capture Settings")) {
            flyout_close(ctx, parent_id);
            set_popup(ctx, parent_id, false);
            open_settings(ctx, state, SettingsCategory::Capture);
        }
    });
}

pub(super) fn show_mic_source_flyout(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    parent_id: Id,
    sub_id: Id,
    row_rect: Rect,
    now_secs: f64,
) {
    let mic = state.snapshot.config.mic_device.clone();
    let mic_on = state.snapshot.config.mic_enabled;
    let ptt = mic_on && state.snapshot.config.mic_input_mode == rewind::config::MicInputMode::PushToTalk;
    let ptt_hint = ptt.then(|| {
        tr_ui(if state.snapshot.mic_ptt_active {
            "PTT Live"
        } else {
            "Mic PTT"
        })
    });
    flyout_submenu(ctx, parent_id, sub_id, row_rect, 300.0, |ui, nav| {
        if flyout_switch_row(
            ui,
            nav,
            sub_id.with("mic_enable"),
            tr_ui("Microphone"),
            ptt_hint,
            mic_on,
        ) {
            state.snapshot.config.mic_enabled = !mic_on;
            state.dispatch_ipc(IpcRequest::SetMicEnabled(!mic_on), now_secs);
        }
        line(ui, 6.0);
        let inputs = state.snapshot.audio_inputs.clone();
        if inputs.is_empty() {
            menu_note(ui, tr_ui("No microphones detected"));
        }
        for name in inputs {
            if flyout_pick(ui, nav, sub_id.with(&name), tr_ui(&name), name == mic) {
                state.snapshot.config.mic_device = name;
                state.push_config_update(now_secs);
                flyout_dismiss(ctx, parent_id, Some(sub_id));
            }
        }
    });
}

pub(super) fn show_audio_source_flyout(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    parent_id: Id,
    sub_id: Id,
    row_rect: Rect,
    now_secs: f64,
) {
    let current = state.snapshot.config.game_audio_device.clone();
    flyout_submenu(ctx, parent_id, sub_id, row_rect, 300.0, |ui, nav| {
        let outputs = state.snapshot.audio_outputs.clone();
        if outputs.is_empty() {
            menu_note(ui, tr_ui("Nothing found"));
        }
        for name in outputs {
            if flyout_pick(ui, nav, sub_id.with(&name), tr_ui(&name), name == current) {
                state.snapshot.config.game_audio_device = name;
                state.push_config_update(now_secs);
                flyout_dismiss(ctx, parent_id, Some(sub_id));
            }
        }
        line(ui, 6.0);
        if flyout_link_row(ui, nav, sub_id.with("audio_settings"), tr_ui("Audio")) {
            flyout_close(ctx, parent_id);
            set_popup(ctx, parent_id, false);
            open_settings(ctx, state, SettingsCategory::Audio);
        }
    });
}

pub fn open_settings(ctx: &egui::Context, state: &mut RewindUiState, category: SettingsCategory) {
    state.settings_category = category;
    state.settings_search.clear();
    settings::jump_to(ctx, category);
    go_to(ctx, state, NavTab::Settings);
}

fn recorder_panel(ui: &mut Ui, state: &mut RewindUiState, id: Id, now_secs: f64) {
    let ctx = ui.ctx().clone();
    let (head, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::hover());
    let title = small_title(ui, tr_ui("Record with Rewind"), head.width() - 60.0);
    paint_galley(ui, head.left(), head.center().y, title);
    let replay_on = state.snapshot.replay_on;
    let switch = Rect::from_center_size(
        Pos2::new(head.right() - 22.0, head.center().y),
        Vec2::new(44.0, 26.0),
    );
    if toggle_at(ui, switch, id.with("replay"), tr_ui("Record with Rewind"), replay_on, true) {
        state.dispatch_ipc(IpcRequest::SetReplay(!replay_on), now_secs);
    }
    ui.add_space(6.0);
    let desktop = state.snapshot.manual_source.as_deref() == Some("Desktop");
    if desktop {
        monitor_picker(ui, state, id, now_secs);
    } else {
        status_box(ui, state, id, now_secs);
    }
    ui.add_space(16.0);

    let length_id = id.with("length");
    let length_open = flyout_is_open(&ctx, id, length_id);
    let (rect, hit) = panel_row_active(ui, id, Icon::Scissors, "Save a clip", length_open);
    let keys = key_labels(&state.snapshot.config.hotkey_save_clip);
    let keys_left=if let Some(k)=crate::ui::pad::hint(ui,"Save Clip") {
        k.paint(ui,Pos2::new(rect.right()-k.width()*0.5,rect.center().y));
        rect.right()-k.width()
    } else {
        let x=rect.right()-keycaps_w(ui,&keys,false);
        keycaps(ui,x,rect.center().y,&keys,false);
        x
    };
    let length = state.snapshot.config.clip_length;
    let short = length.short_label().trim_start_matches("Clip ");
    let w = text_w(ui, short, label_font()) + 36.0;
    let pick = Rect::from_min_size(
        Pos2::new(keys_left - 4.0 - w, rect.center().y - 14.0),
        Vec2::new(w, 28.0),
    );
    let pick_hit = click(ui, pick, id.with("length_pick"), tr_ui("Clip length"), true);
    let pick_bg = if length_open {
        open_fill()
    } else {
        pick_hit.fill(Color32::TRANSPARENT)
    };
    ui.painter().rect_filled(pick, Rounding::same(8.0), pick_bg);
    text_left(
        ui,
        pick.left() + 8.0,
        pick.center().y,
        short,
        label_font(),
        if length_open { ink() } else { pick_hit.muted_to_ink() },
    );
    icon_at(
        ui,
        Pos2::new(pick.right() - 13.0, pick.center().y),
        12.0,
        if flyout_flipped(&ctx, id, length_id) {
            Icon::ChevronLeft
        } else {
            Icon::ChevronRight
        },
        if length_open { ink() } else { ink_muted() },
    );
    let _ = flyout_trigger(
        &ctx,
        id,
        length_id,
        rect,
        pick_hit.clicked(),
        pick_hit.resp.hovered(),
        pick_hit.resp.has_focus(),
    );
    if !pick_hit.clicked() && hit.clicked() {
        flyout_close(&ctx, id);
        state.dispatch_ipc(IpcRequest::SaveClipNow, now_secs);
    }
    show_clip_length_flyout(&ctx, state, id, length_id, rect, now_secs);

    let recording = state.snapshot.recording_active;
    let name = if recording { "Stop Recording" } else { "Long Recording" };
    let (rect, hit) = panel_row(ui, id, if recording { Icon::Pause } else { Icon::Play }, name);
    let keys = key_labels(&state.snapshot.config.hotkey_toggle_recording);
    let left=if let Some(k)=crate::ui::pad::hint(ui,"Toggle Recording") {
        k.paint(ui,Pos2::new(rect.right()-k.width()*0.5,rect.center().y));
        rect.right()-k.width()
    } else {
        let x=rect.right()-keycaps_w(ui,&keys,false);
        keycaps(ui,x,rect.center().y,&keys,false);
        x
    };
    if recording {
        let t = state.snapshot.recording_elapsed_secs;
        let time = format!("{}:{:02}", t / 60, t % 60);
        text_right(ui, left - 12.0, rect.center().y, &time, label_font(), danger());
    }
    if hit.clicked() {
        state.dispatch_ipc(IpcRequest::ToggleRecording, now_secs);
    }

    let on = state.snapshot.config.auto_clip.enabled;
    let watching = state
        .snapshot
        .config
        .auto_clip
        .watching(replay_on, recording);
    let (rect, hit) = panel_row(ui, id, Icon::AutoClipping, "Auto Clip");
    let switch = Rect::from_center_size(
        Pos2::new(rect.right() - 22.0, rect.center().y),
        Vec2::new(44.0, 26.0),
    );
    let status = state.snapshot.auto_clip_status.as_deref().unwrap_or("");
    let word = if !on {
        "OFF"
    } else if !watching {
        "PAUSED"
    } else if status.starts_with("Marking kills") {
        "MARKS"
    } else if status.starts_with("Triggered") {
        "CLIPPED"
    } else if status.starts_with("Waiting") {
        "READY"
    } else {
        "ON"
    };
    text_right(ui, switch.left() - 12.0, rect.center().y, tr_ui(word), micro_font(), ink_muted());
    if toggle_at(ui, switch, id.with("auto"), tr_ui("Auto Clip"), on, true) {
        state.dispatch_ipc(IpcRequest::SetAutoClipEnabled(!on), now_secs);
    } else if hit.clicked() {
        open_settings(&ctx, state, SettingsCategory::AutoClipping);
        set_popup(&ctx, id, false);
    }
    line(ui, 8.0);
    ui.add_space(6.0);

    let source = tr_ui(if desktop { "Desktop" } else { "Game" });
    let src_id = id.with("capture_source");
    let (src_rect, _) = submenu_row(ui, id, src_id, Icon::Games, "Video Capture Source", source, true);
    show_capture_source_flyout(&ctx, state, id, src_id, src_rect, now_secs);

    let cfg = &state.snapshot.config;
    let quality = format!("{} {} FPS", tr_ui(cfg.resolution.label()), cfg.effective_fps());
    let audio = tr_ui(&cfg.game_audio_device).to_owned();
    let mic = tr_ui(&cfg.mic_device).to_owned();
    let mic_shown = if cfg.mic_enabled
        && cfg.mic_input_mode == rewind::config::MicInputMode::PushToTalk
    {
        format!(
            "{} · {mic}",
            tr_ui(if state.snapshot.mic_ptt_active { "PTT Live" } else { "Mic PTT" })
        )
    } else {
        mic
    };

    let qual_id = id.with("quality");
    let (qual_rect, _) = submenu_row(ui, id, qual_id, Icon::Capture, "Quality", &quality, true);
    show_quality_flyout(&ctx, state, id, qual_id, qual_rect, now_secs);

    let mic_id = id.with("mic");
    let (mic_rect, _) = submenu_row(ui, id, mic_id, Icon::Mic, "Microphone Source", &mic_shown, true);
    show_mic_source_flyout(&ctx, state, id, mic_id, mic_rect, now_secs);

    let audio_id = id.with("audio");
    let (audio_rect, _) = submenu_row(ui, id, audio_id, Icon::SoundOn, "Audio Source", &audio, true);
    show_audio_source_flyout(&ctx, state, id, audio_id, audio_rect, now_secs);

    line(ui, 8.0);
    ui.add_space(6.0);
    if link_row(ui, id, Icon::System, "Recorder Settings", "") {
        open_settings(&ctx, state, SettingsCategory::Capture);
        set_popup(&ctx, id, false);
    }
}

fn status_box(ui: &mut Ui, state: &mut RewindUiState, id: Id, now_secs: f64) {
    let status = recorder_status(state);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 64.0), Sense::hover());
    let waiting = status.game.is_none();
    let (title, detail) = if waiting {
        (
            tr_ui("Waiting for game to be detected").to_owned(),
            tr_ui("Click to switch to Screen Capture").to_owned(),
        )
    } else {
        (status.title, status.detail)
    };
    let hit = click(ui, rect, id.with("status"), &title, waiting);
    ui.painter()
        .rect_filled(rect, Rounding::same(12.0), hit.fill(surface_2()));
    let x = rect.left() + 14.0;
    text_fit(ui, x, rect.top() + 21.5, &title, label_font(), ink(), rect.width() - 28.0);
    text_fit(ui, x, rect.top() + 43.0, &detail, caption_font(), ink(), rect.width() - 28.0);
    if hit.clicked() {
        state.dispatch_ipc(
            IpcRequest::SetCaptureSource(Some("Desktop".to_owned())),
            now_secs,
        );
    }
}

pub fn monitor_picker(ui: &mut Ui, state: &mut RewindUiState, id: Id, now_secs: f64) {
    state.ensure_recorder_monitors(ui.ctx(), now_secs);
    let monitors: Vec<(usize, String)> = state
        .recorder_monitors
        .iter()
        .map(|m| (m.index, m.label.clone()))
        .collect();
    let cols = monitors.len().clamp(1, 2);
    let w = (ui.available_width() - 8.0 * (cols - 1) as f32) / cols as f32;
    for (row, chunk) in monitors.chunks(cols).enumerate() {
        let (line, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 84.0), Sense::hover());
        for (col, (index, label)) in chunk.iter().enumerate() {
            let rect = Rect::from_min_size(
                Pos2::new(line.left() + col as f32 * (w + 8.0), line.top()),
                Vec2::new(w, 84.0),
            );
            let hit = click(ui, rect, id.with(("monitor", *index)), label, true);
            ui.painter().rect_filled(rect, Rounding::same(12.0), surface_2());
            if let Some(Some(tex)) = state.recorder_monitor_thumbs.get(row * cols + col) {
                let uv = medal_cover_uv(tex.size_vec2(), rect.size());
                picture(ui, tex.id(), rect, 12.0, uv, Color32::WHITE);
            }
            let band = Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - 28.0), rect.max);
            ui.painter().rect_filled(
                band,
                Rounding {
                    nw: 0.0,
                    ne: 0.0,
                    sw: 12.0,
                    se: 12.0,
                },
                black(0.65),
            );
            text_fit(ui, band.left() + 10.0, band.center().y, label, micro_font(), ink(), w - 20.0);
            if state.snapshot.config.desktop_monitor_index == *index {
                ui.painter()
                    .rect_stroke(rect, Rounding::same(12.0), Stroke::new(2.0_f32, ink()));
            }
            if hit.clicked() {
                state.snapshot.config.desktop_monitor_index = *index;
                state.push_config_update(now_secs);
            }
        }
        ui.add_space(8.0);
    }
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::hover());
    if button_at(ui, rect, id.with("stop"), Look::Danger, NO_ICON, tr_ui("Stop Desktop Capture"), true).clicked() {
        state.dispatch_ipc(IpcRequest::SetCaptureSource(None), now_secs);
    }
}

pub fn clip_length_menu(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    id: Id,
    anchor: Rect,
    now_secs: f64,
) {
    popup(ctx, id, anchor, 240.0, true, false, |ui| {
        menu_note(ui, tr_ui("Save the last"));
        for length in rewind::config::ClipLength::ALL {
            let label = length.settings_label();
            if menu_pick(ui, id.with(label), tr_ui(label), length == state.snapshot.config.clip_length) {
                state.snapshot.config.clip_length = length;
                state.push_config_update(now_secs);
                set_popup(ctx, id, false);
            }
        }
        line(ui, 1.0);
        let (rect, hit) = menu_row(ui, id.with("settings"), tr_ui("Clipping settings"), true, 40.0, false);
        let cy = rect.center().y;
        text_left(ui, rect.left() + 12.0, cy, tr_ui("Clipping settings"), label_font(), ink());
        icon_at(ui, Pos2::new(rect.right() - 18.5, cy), 13.0, Icon::ChevronRight, ink_muted());
        if hit.clicked() {
            set_popup(ctx, id, false);
            open_settings(ctx, state, SettingsCategory::Clipping);
        }
    });
}

pub fn update_text(status: &UpdateStatus) -> String {
    match status {
        UpdateStatus::Idle => format!("Rewind v{CURRENT_VERSION} {}", tr_ui("installed")),
        UpdateStatus::Checking => tr_ui("Checking GitHub Releases...").to_owned(),
        UpdateStatus::UpToDate => format!("Rewind v{CURRENT_VERSION} {}", tr_ui("is up to date")),
        UpdateStatus::Available(info) => format!("{} {}", info.tag_name, tr_ui("is available")),
        UpdateStatus::Downloading(info) => format!("{} {}", tr_ui("Downloading"), info.tag_name),
        UpdateStatus::Error(_, err) => format!("{} {err}", tr_ui("Update failed:")),
        UpdateStatus::CheckFailed(err) => err.clone(),
    }
}

pub fn check_now(state: &mut RewindUiState) {
    if !matches!(
        state.update_status,
        UpdateStatus::Checking | UpdateStatus::Downloading(_)
    ) {
        state.trigger_update_check(true);
    }
}

pub fn updates_button(ui: &mut Ui, state: &mut RewindUiState, rect: Rect) {
    let id = Id::new("v1_updates");
    let hit = click(ui, rect, id, tr_ui("Updates"), true);
    let open = popup_open(ui.ctx(), id);
    let fill = if open { open_fill() } else { hit.fill(Color32::TRANSPARENT) };
    ui.painter().rect_filled(rect, Rounding::same(10.0), fill);
    icon_at(ui, rect.center(), 20.0, Icon::Update, ink());
    let available = !state.store_build
        && matches!(
            state.update_status,
            UpdateStatus::Available(_) | UpdateStatus::Error(..)
        );
    if available {
        let pin = rect.left_top() + Vec2::new(25.0, 8.0);
        ui.painter()
            .circle(pin, 5.0, accent().main, Stroke::new(2.0_f32, canvas()));
    }
    if hit.clicked() {
        set_popup(ui.ctx(), id, !open);
    }
    if !open {
        if available {
            tip(hit.resp, tr_ui("New update available"), tr_ui("Click to see what changed"));
        } else if state.store_build {
            tip(hit.resp, tr_ui("Recent Events"), "");
        } else {
            tip(hit.resp, tr_ui("Updates and recent events"), "");
        }
    }
    let anchor = rect.translate(Vec2::new(-8.0, 3.0));
    popup(ui.ctx(), id, anchor, 360.0, true, true, |ui| {
        if !state.store_build {
            let (head, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 46.0), Sense::hover());
            let label = tr_ui(if matches!(state.update_status, UpdateStatus::Checking) {
                "Checking..."
            } else {
                "Check Now"
            });
            let w = button_w(ui, NO_ICON, label);
            let check = Rect::from_min_size(
                Pos2::new(head.right() - w, head.center().y - 20.0),
                Vec2::new(w, 40.0),
            );
            let room = head.width() - w - 12.0;
            let title = small_title(ui, tr_ui("Updates"), room);
            paint_galley(ui, head.left(), head.top() + 13.0, title);
            let text = update_text(&state.update_status);
            let shown = text_fit(ui, head.left(), head.top() + 38.0, &text, caption_font(), ink_muted(), room);
            ui.interact(shown, id.with("status"), Sense::hover()).on_hover_text(&text);
            if button_at(ui, check, id.with("check"), Look::Primary, NO_ICON, label, true).clicked() {
                check_now(state);
            }
            ui.add_space(16.0);
        }
        let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 16.0), Sense::hover());
        let name = text_left(ui, row.left(), row.center().y, tr_ui("Recent Events"), caption_font(), ink_muted());
        ui.painter().hline(
            name.right() + 16.0..=row.right(),
            row.center().y,
            Stroke::new(1.0_f32, hairline()),
        );
        if state.snapshot.recent_events.is_empty() {
            ui.add_space(16.0);
            let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), Sense::hover());
            text_left(ui, row.left(), row.center().y, tr_ui("Nothing has happened yet"), label_font(), ink());
        }
        for event in state.snapshot.recent_events.iter().take(5) {
            ui.add_space(16.0);
            let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), Sense::hover());
            let cy = row.center().y;
            let time = RewindUiState::format_relative_unix(event.unix_secs);
            let time = text_right(ui, row.right(), cy, &translated_age(&time), caption_font(), ink_muted());
            text_fit(
                ui,
                row.left(),
                cy,
                &tr_message(&event.message),
                label_font(),
                ink(),
                time.left() - row.left() - 12.0,
            );
        }
    });
}

pub fn export_button(
    ui: &mut Ui,
    state: &mut RewindUiState,
    clip: &ClipRecord,
    trim: Option<(f32, f32)>,
    rect: Rect,
    fill: Color32,
    now_secs: f64,
) {
    let id = Id::new(("v1_export", clip.id));
    let cap = state.snapshot.config.custom_export_cap_mb;
    let last = state.last_export_preset();
    let progress = state
        .export_progress
        .as_ref()
        .map(|p| p.load(std::sync::atomic::Ordering::Acquire).min(100));
    let radius = pick(20.0, 12.0);
    let round = Rounding::same(radius);
    if let Some(pct) = progress {
        let hit = click(ui, rect, id.with("cancel"), tr_ui("Cancel"), true);
        ui.painter().rect_filled(rect, round, fill);
        let t = ui
            .ctx()
            .animate_value_with_time(id.with("progress"), pct as f32 / 100.0, HOVER_SECS);
        let done = Rect::from_min_max(
            rect.min,
            Pos2::new(rect.left() + rect.width() * t.max(0.04), rect.bottom()),
        );
        ui.painter()
            .with_clip_rect(done.intersect(ui.clip_rect()))
            .rect_filled(rect, round, surface_3());
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            if hit.hover > 0.5 {
                tr_ui("Cancel").to_owned()
            } else {
                format!("{} {pct}%", tr_ui("Exporting"))
            },
            label_font(),
            ink(),
        );
        if hit.clicked() {
            state.cancel_export(now_secs);
        }
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(60));
        return;
    }
    let run = Rect::from_min_max(rect.min, Pos2::new(rect.right() - 38.0, rect.bottom()));
    let more = Rect::from_min_max(Pos2::new(rect.right() - 37.0, rect.top()), rect.max);
    let label = last.short_label(cap);
    let run_hit = click(ui, run, id.with("run"), tr_ui(&label), true);
    let more_hit = click(ui, more, id.with("more"), tr_ui("Export preset"), true);
    let menu = id.with("menu");
    let open = popup_open(ui.ctx(), menu);
    ui.painter().rect_filled(rect, round, fill);
    let side = |left: f32, right: f32| Rounding {
        nw: left,
        sw: left,
        ne: right,
        se: right,
    };
    ui.painter()
        .rect_filled(run, side(radius, 0.0), run_hit.fill(Color32::TRANSPARENT));
    let more_fill = if open { open_fill() } else { more_hit.fill(Color32::TRANSPARENT) };
    ui.painter().rect_filled(more, side(0.0, radius), more_fill);
    ui.painter().vline(
        run.right() + 0.5,
        rect.center().y - 10.0..=rect.center().y + 10.0,
        Stroke::new(1.0_f32, ink_muted().gamma_multiply(0.5)),
    );
    let label = fit_text_width(ui.painter(), tr_ui(&label), label_font(), run.width() - 48.0);
    let w = text_w(ui, &label, label_font()) + 24.0;
    let x = run.center().x - w * 0.5;
    icon_at(ui, Pos2::new(x + 8.0, rect.center().y), 16.0, Icon::Export, ink());
    text_left(ui, x + 24.0, rect.center().y, &label, label_font(), ink());
    chevron(ui, more.center() - Vec2::new(2.0, 0.0), menu);

    let secs = state.export_duration_secs(clip, trim);
    if run_hit.clicked() {
        state.start_last_export(clip, trim, now_secs);
    }
    let warning = export_long_clip_warning(clip, secs, last).unwrap_or_default();
    tip(run_hit.resp, tr_ui("Runs the last used export preset"), &warning);
    if more_hit.clicked() {
        set_popup(ui.ctx(), menu, !open);
    }
    popup(ui.ctx(), menu, rect, 380.0, true, false, |ui| {
        menu_note(ui, tr_ui("Export preset"));
        for kind in ExportPresetKind::ALL {
            let preset = rewind::transcoder::preset_for_kind(kind, cap);
            let path = clip.file_path.to_ascii_lowercase();
            let (enabled, detail) = if preset.requires_encode() && secs > MAX_ENCODE_DURATION_SECS {
                (false, tr_ui("Too long to encode (trim to <= 10m)").to_owned())
            } else if kind == ExportPresetKind::OriginalQuality
                && !(path.ends_with(".mp4") || path.ends_with(".mkv"))
            {
                (false, tr_ui("MP4 / MKV clips only").to_owned())
            } else {
                (true, export_preview_text(preset, clip, secs))
            };
            let option = Opt {
                label: tr_ui(kind.label()).to_owned(),
                detail: Some(detail),
                enabled,
            };
            if menu_option(ui, menu.with(kind.label()), &option, last.kind == kind) {
                set_popup(ui.ctx(), menu, false);
                if kind == ExportPresetKind::Discord {
                    state.start_discord_encode(clip, trim, now_secs);
                } else {
                    state.start_export(clip, preset, trim, now_secs);
                }
            }
            if kind == ExportPresetKind::CustomSizeCap {
                let (row, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::hover());
                for (i, mb) in [10_u32, 25, 50, 100].into_iter().enumerate() {
                    let chip = Rect::from_min_size(
                        Pos2::new(row.left() + 12.0 + i as f32 * 86.0, row.top() + 2.0),
                        Vec2::new(80.0, 30.0),
                    );
                    let label = format!("{mb} MB");
                    let hit = click(ui, chip, menu.with(mb), &label, true);
                    let (fill, fg) = if mb == cap {
                        (hit.fill_button(accent().button), accent().on_button)
                    } else {
                        (hit.fill(surface_3()), ink())
                    };
                    ui.painter().rect_filled(chip, Rounding::same(pick(15.0, 9.0)), fill);
                    ui.painter().text(
                        chip.center(),
                        egui::Align2::CENTER_CENTER,
                        label,
                        caption_font(),
                        fg,
                    );
                    if hit.clicked() {
                        state.snapshot.config.custom_export_cap_mb = mb;
                        state.push_config_update(now_secs);
                    }
                }
            }
        }
        ui.add_space(8.0);
        let exports_note = if state.store_build {
            tr_fill(
                "Exports are saved to {} and copied to the clipboard.",
                &[&rewind::transcoder::exports_dir().display().to_string()],
            )
        } else {
            tr_ui("Exports are saved to %APPDATA%\\Rewind\\exports and copied to the clipboard.")
                .to_owned()
        };
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.add(
                egui::Label::new(
                    RichText::new(exports_note)
                        .font(caption_font())
                        .color(ink_muted()),
                )
                .wrap(),
            );
        });
        ui.add_space(6.0);
    });
}
