use super::*;
use rewind::audio::{exe_matches_entry, SoundCueKind};
use rewind::ipc::DaemonSnapshot;
use rewind::config::{
    AppLanguage, AutoClipGameSpec, AutoClipSensitivity, ColorAdjust, CustomAudioTrack, EcoMode,
    KeystrokeConfig, MicInputMode, OverlayMode, OverlayPosition, SharpenLevel,
    FASTEST_UNPROBED_H264_FPS, MAX_CUSTOM_AUDIO_TRACKS, MAX_FPS, MIN_FPS,
};

pub struct Page {
    pub group: &'static str,
    pub categories: &'static [SettingsCategory],
    icon: Icon,
    pub title: &'static str,
    pub text: &'static str,
    rows: &'static [&'static str],
    pub advanced: &'static [&'static str],
}

pub static PAGES: [Page; 9] = [
    Page {
        group: "RECORDING",
        categories: &[SettingsCategory::Capture],
        icon: Icon::Capture,
        title: "Video",
        text: "How sharp your clips are, and how much space they take.",
        rows: &[
            "Quality",
            "Resolution & Frame Rate",
            "Stretch Recording to 16:9",
            "CQP Quality Target",
            "CBR Bitrate Target",
            "Encoder",
            "Video Codec & Container",
            "Hardware Encoder & Rate Control",
            "Picture Adjustments",
            "Colors",
            "Color Preview",
            "Brightness",
            "Contrast",
            "Saturation",
            "Hue",
            "Capture Sharpening (Experimental)",
            "Performance",
            "Low-End / Eco Mode",
            "VSync / Refresh Rate",
        ],
        advanced: &[
            "Low-End / Eco Mode",
            "VSync / Refresh Rate",
        ],
    },
    Page {
        group: "RECORDING",
        categories: &[SettingsCategory::Audio],
        icon: Icon::Audio,
        title: "Audio",
        text: "What gets recorded, and how loud it is.",
        rows: &[
            "Recording",
            "Game Audio (System Loopback)",
            "Microphone Device",
            "Microphone Mode",
            "Push to Talk",
            "Tracks",
            "Separate Audio Tracks",
            "Voice / Comms Track",
            "Music / Media Track",
            "Custom Audio Tracks",
            "Custom Keybind Sounds",
            "Volume",
            "Record Start",
            "Record Stop",
            "Microphone Unmute",
            "Microphone Mute",
            "Troubleshooting",
            "Audio Diagnostics Log",
        ],
        advanced: &[
            "Audio Diagnostics Log",
        ],
    },
    Page {
        group: "CLIPS",
        categories: &[SettingsCategory::Clipping, SettingsCategory::Storage, SettingsCategory::Snipping],
        icon: Icon::Clipping,
        title: "Clipping & Storage",
        text: "How long clips are, when Rewind saves them, and where they go.",
        rows: &[
            "Saving clips",
            "Clip Length",
            "Post-Clip Tail (Instant)",
            "Allow Overlapping Clips",
            "Voice Clip Trigger (\"Rewind, clip that\")",
            "Playback & Editing",
            "Clip Editor",
            "Clip Aspect Ratio",
            "Storage",
            "Clips Folder",
            "Import from Another Clipper",
            "Maximum Storage Limit",
            "Auto-Delete Oldest Clips",
            "Snipping Tool",
            "Take Snip",
            "Snipping Hotkey",
            "Replace Windows Snip (Win+Shift+S)",
            "Auto-Copy Lossless Image",
            "Auto-Save Lossless PNG",
        ],
        advanced: &[
            "Clip Editor",
            "Clip Aspect Ratio",
        ],
    },
    Page {
        group: "CLIPS",
        categories: &[SettingsCategory::AutoClipping, SettingsCategory::Games],
        icon: Icon::AutoClipping,
        title: "Auto Clip",
        text: "Rewind saves the big moments for you.",
        rows: &[
            "Game Detection",
            "Game Recognition",
            "Auto-Switch to Game Capture",
            "Recognized Game Executables",
            "Ignored Executables & Apps",
            "When to clip",
            "Enable Auto Clip",
            "Mark Kills Only (Don't Auto-Save)",
            "Loud Moment Detection (Any Game)",
            "Loud Moment Sensitivity",
            "Counter-Strike 2 & Dota 2",
            "League of Legends",
            "Clip Timing",
            "Combine Nearby Moments",
            "Wait Between Clips",
            "What gets clipped",
        ],
        advanced: &[
            "Combine Nearby Moments",
            "Wait Between Clips",
        ],
    },
    Page {
        group: "IN GAME",
        categories: &[SettingsCategory::Hotkeys, SettingsCategory::Overlay],
        icon: Icon::Hotkeys,
        title: "Hotkeys & Overlay",
        text: "Your shortcuts, and what you see while you play.",
        rows: &[
            "Hotkeys",
            "Open / Close Rewind",
            "Save Clip",
            "Second Save Clip",
            "Toggle Recording",
            "Toggle Instant Replay",
            "Toggle Microphone",
            "Push to Talk",
            "Snipping Tool",
            "Popup Notifications",
            "Popup",
            "Overlay Mode",
            "Screen Corner",
            "Preview Notification",
            "Customize popup",
            "Display Duration",
            "Opacity",
            "Smooth Animation",
            "Hide from Recordings",
            "Keystrokes",
            "What Your Clips Show",
            "Keystroke Input",
            "Controller Symbols",
            "Keystroke Preview",
            "Keystroke Corner",
            "Keystroke Size",
            "Keystroke Distance",
            "Keystroke Opacity",
            "Show Mouse Buttons",
            "Also on Desktop",
        ],
        advanced: &[
            "Display Duration",
            "Opacity",
            "Smooth Animation",
            "Hide from Recordings",
        ],
    },
    Page {
        group: "APP",
        categories: &[SettingsCategory::Personalization, SettingsCategory::Discord],
        icon: Icon::Personalization,
        title: "Appearance",
        text: "Make Rewind look like yours.",
        rows: &[
            "Theme",
            "Interface Theme",
            "App Size",
            "Accent Color",
            "Profile",
            "Profile Picture",
            "Display Name",
            "Background",
            "Background Image / Video",
            "Background Blur",
            "Background Brightness",
            "Auto-Adjust Palette from Background",
            "Integrations",
            "Show Activity on Discord",
            "SteamGridDB Game Icons (Optional)",
            "Cloud Storage (Optional)",
        ],
        advanced: &[
            "SteamGridDB Game Icons (Optional)",
        ],
    },
    Page {
        group: "APP",
        categories: &[SettingsCategory::Share],
        icon: Icon::Export,
        title: "Share Settings",
        text: "Copy a short code to share your setup.",
        rows: &[
            "Export",
            "Theme & Colors",
            "Overlay & Keystrokes",
            "Video & Clipping",
            "Hotkeys",
            "Import",
            "Paste Share Code",
        ],
        advanced: &[],
    },
    Page {
        group: "APP",
        categories: &[SettingsCategory::System, SettingsCategory::Updates],
        icon: Icon::System,
        title: "System",
        text: "How Rewind starts and behaves on your PC.",
        rows: &[
            "Startup & language",
            "Language",
            "Start with Windows",
            "Auto-Start Screen Capture on Launch",
            "Close UI on Game Launch",
            "Welcome & Quick Tour",
            "Updates",
            "Check Now",
            "Releases",
        ],
        advanced: &[],
    },
    Page {
        group: "APP",
        categories: &[SettingsCategory::Info],
        icon: Icon::Info,
        title: "Info",
        text: "Who made Rewind, and where to find us.",
        rows: &[
            "Support",
            "Problem Report",
            "Creator",
            "Credits",
            "GitHub",
            "Discord",
            "Instagram",
            "Biobuch",
            "Louss",
            "redivonaut",
            "Ash",
            "mousEHEHE",
            "Giuliano",
        ],
        advanced: &[],
    },
];

#[cfg(test)]
pub fn last_page() -> SettingsCategory {
    PAGES[PAGES.len() - 1].categories[0]
}

pub fn page_of(category: SettingsCategory) -> usize {
    PAGES
        .iter()
        .position(|p| p.categories.contains(&category))
        .unwrap_or(0)
}

fn page_note(state: &RewindUiState, category: SettingsCategory) -> String {
    let snap = &state.snapshot;
    let hw = &snap.hardware;
    match category {
        SettingsCategory::Capture if !hw.gpu_name.is_empty() => format!(
            "{} ({} • {} MB VRAM) • {:.0} MB RAM",
            hw.gpu_name, hw.encoder_backend, hw.vram_mb, snap.daemon_ram_mb
        ),
        SettingsCategory::Clipping => {
            format!("~{} MB RAM", snap.config.ring_buffer_budget_bytes() / (1024 * 1024))
        }
        _ => String::new(),
    }
}

fn row_icon(title: &str) -> Option<Icon> {
    Some(match title {
        "Resolution & Frame Rate"
        | "Stretch Recording to 16:9"
        | "Auto-Start Screen Capture on Launch"
        | "Background Image / Video"
        | "Clip Aspect Ratio"
        | "VSync / Refresh Rate"
        | "App Size" => Icon::Capture,
        "Video Codec & Container" | "Clip Editor" => Icon::Clipping,
        "Hardware Encoder & Rate Control" | "Low-End / Eco Mode" | "Language" => Icon::Settings,
        "CQP Quality Target" | "CBR Bitrate Target" | "Capture Sharpening (Experimental)" => Icon::AutoClipping,
        "Clip Length"
        | "Post-Clip Tail (Instant)"
        | "Allow Overlapping Clips"
        | "Combine Nearby Moments"
        | "Wait Between Clips"
        | "Display Duration" => Icon::Clock,
        "Voice Clip Trigger (\"Rewind, clip that\")" | "Microphone Device" | "Microphone Mode"
        | "Voice / Comms Track" => Icon::Mic,
        "Auto-Switch to Game Capture"
        | "Counter-Strike 2 & Dota 2"
        | "League of Legends"
        | "Game Audio (System Loopback)"
        | "Recognized Game Executables"
        | "Ignored Executables & Apps"
        | "SteamGridDB Game Icons (Optional)"
        | "Cloud Storage (Optional)" => Icon::Games,
        "Enable Auto Clip" | "Mark Kills Only (Don't Auto-Save)" => Icon::Scissors,
        "Loud Moment Detection (Any Game)"
        | "Loud Moment Sensitivity"
        | "Separate Audio Tracks"
        | "Music / Media Track"
        | "Custom Audio Tracks"
        | "Volume" => Icon::Audio,
        "Take Snip" | "Replace Windows Snip (Win+Shift+S)" => Icon::Snipping,
        "Snipping Hotkey" | "Second Save Clip" => Icon::Hotkeys,
        "HEVC Playback Extension Missing" => Icon::Info,
        "Auto-Copy Lossless Image" | "Problem Report" => Icon::Copy,
        "Auto-Save Lossless PNG" | "Audio Diagnostics Log" | "Clips Folder" => Icon::Folder,
        "Import from Another Clipper"
        | "Paste Share Code" => Icon::Export,
        "Maximum Storage Limit" => Icon::Storage,
        "Auto-Delete Oldest Clips" => Icon::Trash,
        "Overlay Mode" | "Screen Corner" | "Opacity" | "Keystroke Preview"
        | "Keystroke Corner" | "Keystroke Distance" | "Keystroke Opacity" => Icon::Overlay,
        "What Your Clips Show"
        | "Keystroke Input"
        | "Controller Symbols"
        | "Keystroke Size"
        | "Show Mouse Buttons" => Icon::Hotkeys,
        "Also on Desktop" | KEYSTROKE_WAIT => Icon::Capture,
        "Preview Notification" | "Smooth Animation" | "Welcome & Quick Tour" => Icon::Play,
        "Hide from Recordings" => Icon::Bell,
        "Interface Theme"
        | "Color Preview"
        | "Brightness"
        | "Contrast"
        | "Saturation"
        | "Hue"
        | "Background Blur"
        | "Background Brightness"
        | "Auto-Adjust Palette from Background"
        | "Accent Color" => Icon::Personalization,
        "Profile Picture" | "Display Name" => Icon::Edit,
        "Show Activity on Discord" => Icon::Discord,
        "Start with Windows" | "Close UI on Game Launch" => Icon::System,
        _ => return None,
    })
}

pub fn found(text: &str, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    let hit = |s: &str| s.to_lowercase().contains(&query);
    !query.is_empty() && (hit(text) || hit(rewind::i18n::tr_search(ui_lang(), text)))
}

fn hidden_in_store(row: &str) -> bool {
    matches!(
        row,
        "Updates" | "Check Now" | "Releases" | "Replace Windows Snip (Win+Shift+S)"
    )
}

fn page_matches(page: &Page, query: &str, store_build: bool) -> bool {
    query.trim().is_empty()
        || found(page.title, query)
        || page
            .rows
            .iter()
            .chain(page.advanced)
            .filter(|r| !store_build || !hidden_in_store(r))
            .any(|r| found(r, query))
}

fn shown_page(category: SettingsCategory, query: &str, store_build: bool) -> usize {
    let current = page_of(category);
    if page_matches(&PAGES[current], query, store_build) {
        return current;
    }
    PAGES
        .iter()
        .position(|p| page_matches(p, query, store_build))
        .unwrap_or(current)
}

#[derive(Clone, Copy, PartialEq)]
enum Spot {
    Section(SettingsCategory),
    FirstMatch,
}

#[derive(Clone, Copy)]
struct Jump {
    to: Spot,
    y: Option<f32>,
    frames: u8,
}

fn jump_id() -> Id {
    Id::new("v1_settings_jump")
}

fn find_id() -> Id {
    Id::new("v1_settings_find")
}

pub fn jump_to(ctx: &egui::Context, category: SettingsCategory) {
    jump(ctx, Spot::Section(category));
}

fn jump(ctx: &egui::Context, to: Spot) {
    ctx.data_mut(|d| d.insert_temp(jump_id(), Jump { to, y: None, frames: 3 }));
}

pub fn land_section(ui: &Ui, category: SettingsCategory) {
    land(ui, Spot::Section(category), ui.cursor().top());
}

pub fn note_search(ctx: &egui::Context, query: &str) {
    let last = ctx.data(|d| d.get_temp::<String>(find_id())).unwrap_or_default();
    if last != query {
        ctx.data_mut(|d| d.insert_temp(find_id(), query.to_owned()));
        if !query.is_empty() {
            jump(ctx, Spot::FirstMatch);
        }
    }
}

pub fn land_setting(ui: &Ui, title: &str) {
    let query = ui.data(|d| d.get_temp::<String>(find_id())).unwrap_or_default();
    if found(title, &query) {
        land(ui, Spot::FirstMatch, ui.cursor().top() - 24.0);
    }
}

pub fn mark_top(ui: &Ui) {
    let top = ui.min_rect().top();
    ui.data_mut(|d| d.insert_temp(jump_id(), top));
}

fn land(ui: &Ui, spot: Spot, top: f32) {
    ui.data_mut(|d| {
        if let Some(mut jump) = d.get_temp::<Jump>(jump_id()) {
            if jump.to == spot && jump.y.is_none() {
                jump.y = Some(top - d.get_temp::<f32>(jump_id()).unwrap_or(top));
                d.insert_temp(jump_id(), jump);
            }
        }
    });
}

pub fn finish_jump(ctx: &egui::Context, page: &Page, scroll: &str) {
    let Some(mut jump) = ctx.data(|d| d.get_temp::<Jump>(jump_id())) else {
        return;
    };
    let y = match jump.to {
        Spot::Section(category) if page.categories.first() == Some(&category) => Some(0.0),
        _ => jump.y,
    };
    let scroll = Id::new(("smooth_bounce_scroll", scroll));
    ctx.data_mut(|d| {
        if let (Some(y), Some(mut s)) = (y, d.get_temp::<BounceScrollState>(scroll)) {
            s.target_y = y.clamp(0.0, s.last_max_y);
            s.current_y = s.target_y;
            d.insert_temp(scroll, s);
        }
        jump.frames -= 1;
        jump.y = None;
        if jump.frames == 0 {
            d.remove::<Jump>(jump_id());
        } else {
            d.insert_temp(jump_id(), jump);
        }
    });
    ctx.request_repaint();
}

pub struct Fold {
    pub title: &'static str,
    pub names: &'static [&'static str],
    pub category: Option<SettingsCategory>,
}

pub const COLOR_FOLD: Fold = Fold {
    title: "Picture Adjustments",
    names: &[
        "Color Preview",
        "Brightness",
        "Contrast",
        "Saturation",
        "Hue",
        "Capture Sharpening (Experimental)",
    ],
    category: None,
};

pub const POPUP_FOLD: Fold = Fold {
    title: "Customize popup",
    names: &[
        "Display Duration",
        "Opacity",
        "Smooth Animation",
        "Hide from Recordings",
    ],
    category: None,
};

pub const GAMES_FOLD: Fold = Fold {
    title: "Game Recognition",
    names: &[
        "Recognized Game Executables",
        "Ignored Executables & Apps",
    ],
    category: None,
};

pub const TIMING_FOLD: Fold = Fold {
    title: "Clip Timing",
    names: &[
        "Combine Nearby Moments",
        "Wait Between Clips",
    ],
    category: None,
};

pub const SOUND_FOLD: Fold = Fold {
    title: "Custom Keybind Sounds",
    names: &[
        "Volume",
        "Save Clip",
        "Record Start",
        "Record Stop",
        "Microphone Unmute",
        "Microphone Mute",
        "Toggle Instant Replay",
    ],
    category: None,
};

pub const SNIP_FOLD: Fold = Fold {
    title: "Snipping Tool",
    names: &[
        "Take Snip",
        "Snipping Hotkey",
        "Replace Windows Snip (Win+Shift+S)",
        "Auto-Copy Lossless Image",
        "Auto-Save Lossless PNG",
    ],
    category: Some(SettingsCategory::Snipping),
};

pub const SNIP_FOLD_STORE: Fold = Fold {
    title: "Snipping Tool",
    names: &[
        "Take Snip",
        "Snipping Hotkey",
        "Auto-Copy Lossless Image",
        "Auto-Save Lossless PNG",
    ],
    category: Some(SettingsCategory::Snipping),
};

pub const KEYSTROKE_FOLD: Fold = Fold {
    title: "Keystrokes",
    names: &[
        "What Your Clips Show",
        "Keystroke Input",
        "Controller Symbols",
        "Keystroke Preview",
        "Keystroke Corner",
        "Keystroke Size",
        "Keystroke Distance",
        "Keystroke Opacity",
        "Show Mouse Buttons",
        "Also on Desktop",
    ],
    category: None,
};

pub fn advanced_fold(category: SettingsCategory) -> Fold {
    Fold { title: "Advanced", names: PAGES[page_of(category)].advanced, category: None }
}

impl Fold {
    pub fn id(&self) -> Id {
        Id::new(("settings_fold", self.title, self.names))
    }

    pub fn has(&self, query: &str) -> bool {
        found(self.title, query) || self.names.iter().any(|n| found(n, query))
    }

    pub fn inside(&self) -> String {
        self.names.iter().map(|n| tr_ui(n)).collect::<Vec<_>>().join(", ")
    }

    pub fn ready(&self, ui: &Ui, query: &str, hit: bool) {
        motion::search_fold(ui.ctx(), self.id(), query, hit);
        let Some(category) = self.category else {
            return;
        };
        let jump = ui.data(|d| d.get_temp::<Jump>(jump_id()));
        if jump.is_some_and(|j| j.to == Spot::Section(category)) {
            motion::open_fold(ui.ctx(), self.id());
        }
        land_section(ui, category);
    }
}

pub fn start_import(state: &mut RewindUiState) {
    state.show_import_modal = true;
    state.external_scan_done = false;
    state.send_async(IpcRequest::ScanExternalClips);
}

pub fn render(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64) {
    let area = ui.available_rect_before_wrap();
    let query = state.settings_search.trim().to_lowercase();
    note_search(ui.ctx(), &query);
    let place = shown_page(state.settings_category, &query, state.store_build);
    let (nav_left, nav_right) = pick((40.0, 252.0), (23.0, 250.0));
    let nav = Rect::from_min_max(
        Pos2::new(area.left() + nav_left, area.top()),
        Pos2::new(area.left() + nav_right, area.bottom()),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(nav), |ui| {
        smooth_bounce_scroll(ui, "v1_settings_menu", |ui| {
            if refresh() {
                refresh_menu(ui, state, place);
            } else {
                menu(ui, state, place);
            }
        });
    });
    let info = &PAGES[place];
    let (t, side) = motion::swap(ui.ctx(), Id::new("v1_settings_page"), place as i32, motion::PAGE);
    let content = Rect::from_min_max(Pos2::new(nav.right() + pick(8.0, -9.0), area.top()), area.max)
        .translate(Vec2::new(0.0, side * (1.0 - t) * 12.0));
    ui.ctx().data_mut(|d| {
        d.insert_temp(Id::new("pad_settings_content_rect"), content);
    });
    ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
        ui.multiply_opacity(t);
        compact(|| page(ui, info.title, |ui| {
            ui.set_max_width(ui.available_width().min(pick(900.0, 1080.0)));
            mark_top(ui);
            page_title(ui, tr_ui(info.title));
            let text = tr_ui(info.text);
            if refresh() {
                let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), Sense::hover());
                let cy = row.center().y;
                let used = text_fit(ui, row.left(), cy, text, label_font(), ink_muted(), row.width());
                let note = page_note(state, info.categories[0]);
                if used.right() + 24.0 + text_w(ui, &note, caption_font()) <= row.right() {
                    text_right(ui, row.right(), cy, &note, caption_font(), INK_DIM);
                }
                ui.add_space(8.0);
            } else {
                ui.add_space(4.0);
                ui.label(RichText::new(text).font(label_font()).color(ink_muted()));
                ui.add_space(8.0);
            }
            let changed = match info.categories[0] {
                SettingsCategory::Audio => audio(ui, state, now_secs),
                SettingsCategory::Clipping => clips(ui, state, now_secs),
                SettingsCategory::AutoClipping => auto_clip(ui, state, now_secs),
                SettingsCategory::Hotkeys => hotkeys_and_overlay(ui, state, now_secs),
                SettingsCategory::Personalization => appearance(ui, state, now_secs),
                SettingsCategory::Share => {
                    share_settings(ui, state, now_secs);
                    false
                }
                SettingsCategory::System => system(ui, state),
                SettingsCategory::Info => {
                    about(ui, state, now_secs);
                    false
                }
                _ => video(ui, state, now_secs),
            };
            if changed {
                state.pending_config_update = Some(state.snapshot.config.clone());
                state.pending_config_at = now_secs;
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(80));
            }
        }));
    });
    finish_jump(ui.ctx(), info, info.title);
}

fn menu(ui: &mut Ui, state: &mut RewindUiState, current: usize) {
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    ui.add_space(32.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(200.0, 40.0), Sense::hover());
    search_field(
        ui,
        rect,
        Id::new("v1_settings_search"),
        &mut state.settings_search,
        tr_ui("Search Settings"),
        10.0,
        glass(surface_1()),
    );
    let mark = ui.painter().add(Shape::Noop);
    let mut group = "";
    for (i, page) in PAGES.iter().enumerate() {
        if !page_matches(page, &state.settings_search, state.store_build) {
            continue;
        }
        if group != page.group {
            group = page.group;
            ui.add_space(16.0);
            let (label, _) = ui.allocate_exact_size(Vec2::new(200.0, 22.0), Sense::hover());
            text_left(ui, label.left() + 14.0, label.center().y, tr_ui(group), micro_font(), ink_muted());
        }
        ui.add_space(2.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(200.0, 40.0), Sense::hover());
        let id = Id::new(("v1_settings", page.title));
        let hit = click(ui, rect, id, tr_ui(page.title), true);
        ui.ctx().data_mut(|d| {
            d.insert_temp(id.with("pad_settings_cat"), page.categories[0]);
        });
        let selected = i == current;
        if selected {
            highlight(ui, mark, Id::new("v1_settings_mark"), page.title, rect, 10.0);
        }
        let color = selected_ink(ui, id, &hit, selected);
        ui.painter()
            .rect_filled(rect, Rounding::same(10.0), hit.fill(Color32::TRANSPARENT));
        let cy = rect.center().y;
        icon_at(ui, Pos2::new(rect.left() + 23.0, cy), 18.0, page.icon, color);
        text_fit(ui, rect.left() + 42.0, cy, tr_ui(page.title), label_font(), color, 150.0);
        if hit.clicked() {
            state.settings_category = page.categories[0];
            let scroll = Id::new(("smooth_bounce_scroll", page.title));
            ui.data_mut(|d| d.remove::<BounceScrollState>(scroll));
        }
    }
    if group.is_empty() {
        ui.add_space(32.0);
        let (row, _) = ui.allocate_exact_size(Vec2::new(200.0, 22.0), Sense::hover());
        text_left(ui, row.left() + 14.0, row.center().y, tr_ui("Nothing found"), label_font(), ink_muted());
    }
    ui.add_space(32.0);
}

fn refresh_menu(ui: &mut Ui, state: &mut RewindUiState, current: usize) {
    const W: f32 = 227.0;
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    ui.add_space(20.0);
    let (head, _) = ui.allocate_exact_size(Vec2::new(W, 40.0), Sense::hover());
    let logo = Rect::from_min_size(head.min + Vec2::new(8.0, 4.0), Vec2::splat(32.0));
    shell::paint_logo(ui, state, logo, 9.0);
    let x = logo.right() + 12.0;
    text_left(ui, x, head.top() + 12.0, "Rewind", font(13.5, Weight::SemiBold), ink());
    let version = format!("v{CURRENT_VERSION} • {:.0} MB", state.snapshot.daemon_ram_mb);
    text_left(ui, x, head.top() + 29.0, &version, caption_font(), ink_muted());
    ui.add_space(8.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(W, 34.0), Sense::hover());
    let id = Id::new("v1_settings_search");
    let hint = tr_ui("Find a setting");
    search_field(ui, rect, id, &mut state.settings_search, hint, 9.0, glass(surface_1()));
    let mark = ui.painter().add(Shape::Noop);
    let mut group = "";
    for (i, page) in PAGES.iter().enumerate() {
        if !page_matches(page, &state.settings_search, state.store_build) {
            continue;
        }
        if group != page.group {
            group = page.group;
            ui.add_space(9.0);
            let (label, _) = ui.allocate_exact_size(Vec2::new(W, 22.0), Sense::hover());
            text_left(ui, label.left() + 12.0, label.center().y, tr_ui(group), micro_font(), INK_DIM);
        }
        let (rect, _) = ui.allocate_exact_size(Vec2::new(W, 35.0), Sense::hover());
        ui.add_space(1.0);
        let id = Id::new(("v1_settings", page.title));
        let hit = click(ui, rect, id, tr_ui(page.title), true);
        ui.ctx().data_mut(|d| {
            d.insert_temp(id.with("pad_settings_cat"), page.categories[0]);
        });
        let selected = i == current;
        if selected {
            let at = motion::glide(ui, Id::new("v1_settings_mark"), page.title, rect);
            let fill = egui::epaint::RectShape::filled(at, Rounding::same(10.0), glass(surface_2()));
            ui.painter().set(mark, fill);
        }
        let on = ui
            .ctx()
            .animate_bool_with_time(id.with("selected"), selected, HOVER_SECS);
        ui.painter()
            .rect_filled(rect, Rounding::same(10.0), hit.fill(Color32::TRANSPARENT));
        let cy = rect.center().y;
        let icon_color = lerp_color(hit.muted_to_ink(), accent().main, on);
        icon_at(ui, Pos2::new(rect.left() + 21.0, cy), 16.0, page.icon, icon_color);
        let color = lerp_color(hit.muted_to_ink(), ink(), on);
        text_fit(ui, rect.left() + 40.0, cy, tr_ui(page.title), label_font(), color, W - 52.0);
        if hit.clicked() {
            state.settings_category = page.categories[0];
            let scroll = Id::new(("smooth_bounce_scroll", page.title));
            ui.data_mut(|d| d.remove::<BounceScrollState>(scroll));
        }
    }
    if group.is_empty() {
        ui.add_space(26.0);
        let (row, _) = ui.allocate_exact_size(Vec2::new(W, 22.0), Sense::hover());
        text_left(ui, row.left() + 12.0, row.center().y, tr_ui("Nothing found"), label_font(), ink_muted());
    }
    ui.add_space(20.0);
}

fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::none()
        .fill(glass(surface_1()))
        .stroke(Stroke::new(1.0_f32, hairline()))
        .rounding(Rounding::same(pick(14.0, 15.0)))
        .inner_margin(pick(Margin::symmetric(20.0, 16.0), Margin::symmetric(18.0, 15.0)))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
    ui.add_space(16.0);
}

fn section_card(
    ui: &mut Ui,
    icon: Icon,
    title: &str,
    category: Option<SettingsCategory>,
    add: impl FnOnce(&mut Ui),
) {
    let top = ui.cursor().top();
    if let Some(category) = category {
        land(ui, Spot::Section(category), top);
    }
    if found(title, &ui.data(|d| d.get_temp::<String>(find_id())).unwrap_or_default()) {
        land(ui, Spot::FirstMatch, top - 12.0);
    }
    card(ui, |ui| {
        let (head, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::hover());
        let cy = head.center().y;
        icon_at(ui, Pos2::new(head.left() + 9.0, cy), 16.0, icon, accent().main);
        let title_font = font(14.5, Weight::SemiBold);
        text_fit(ui, head.left() + 26.0, cy, tr_ui(title), title_font, ink(), head.width() - 28.0);
        ui.add_space(4.0);
        add(ui);
    });
}

fn inset_fold(
    ui: &mut Ui,
    icon: Icon,
    fold: &Fold,
    status: Option<String>,
    add: impl FnOnce(&mut Ui),
) {
    let id = fold.id();
    let query = ui.data(|d| d.get_temp::<String>(find_id())).unwrap_or_default();
    ui.add_space(14.0);
    fold.ready(ui, &query, fold.has(&query));
    let open = motion::fold_open(ui.ctx(), id);
    egui::Frame::none()
        .fill(on_card(surface_2()))
        .stroke(Stroke::new(1.0_f32, hairline()))
        .rounding(Rounding::same(12.0))
        .inner_margin(Margin::symmetric(16.0, 10.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::hover());
            if found(fold.title, &query) {
                land(ui, Spot::FirstMatch, rect.top() - 12.0);
            }
            let title = tr_ui(fold.title);
            let hit = click(ui, rect, id, title, true);
            hit.resp.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::CollapsingHeader, true, open, title)
            });
            if hit.hover > 0.01 {
                ui.painter().rect_filled(
                    rect.expand2(Vec2::new(6.0, 2.0)),
                    Rounding::same(8.0),
                    hit.fill(Color32::TRANSPARENT),
                );
            }
            let cy = rect.center().y;
            let icon_col = if open { accent().main } else { ink_muted() };
            icon_at(ui, Pos2::new(rect.left() + 8.0, cy), 15.0, icon, icon_col);
            let title_col = if open { accent().main } else { ink() };
            let name = text_fit(
                ui,
                rect.left() + 25.0,
                cy,
                title,
                font(13.5, Weight::SemiBold),
                title_col,
                (rect.width() - 60.0).max(40.0),
            );
            let turn = motion::fold_turn(ui.ctx(), id);
            arrow(ui, Pos2::new(rect.right() - 10.0, cy), turn, Vec2::new(3.4, 1.7), ink_muted());
            if !open {
                let inside = status.unwrap_or_else(|| fold.inside());
                let room = rect.right() - 28.0 - name.right() - 16.0;
                if room > 40.0 {
                    let fitted = fit_text_width(ui.painter(), &inside, caption_font(), room);
                    text_right(ui, rect.right() - 26.0, cy, &fitted, caption_font(), ink_muted());
                }
            }
            if hit.clicked() {
                motion::turn_fold(ui.ctx(), id);
            }
            motion::fold(ui, id, rect, |ui| {
                ui.add_space(6.0);
                add(ui);
                ui.add_space(4.0);
            });
        });
}

fn folding(
    ui: &mut Ui,
    icon: Icon,
    fold: &Fold,
    status: Option<String>,
    switch: Option<&mut bool>,
    add: impl FnOnce(&mut Ui),
) -> bool {
    let id = fold.id();
    let query = ui.data(|d| d.get_temp::<String>(find_id())).unwrap_or_default();
    fold.ready(ui, &query, fold.has(&query));
    let open = motion::fold_open(ui.ctx(), id);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 52.0), Sense::hover());
    if found(fold.title, &query) {
        land(ui, Spot::FirstMatch, rect.top() - 12.0);
    }
    let title = tr_ui(fold.title);
    let hit = click(ui, rect, id, title, true);
    hit.resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::CollapsingHeader, true, open, title)
    });
    ui.painter().rect(
        rect,
        Rounding::same(pick(14.0, 15.0)),
        hit.fill(glass(surface_1())),
        Stroke::new(1.0_f32, hairline()),
    );
    let cy = rect.center().y;
    let left = rect.left() + pick(20.0, 18.0);
    icon_at(ui, Pos2::new(left + 8.0, cy), 16.0, icon, accent().main);
    let right = rect.right() - if switch.is_some() { 104.0 } else { 44.0 };
    let title_font = font(14.5, Weight::SemiBold);
    let name = text_fit(ui, left + 26.0, cy, title, title_font, ink(), (right - left - 26.0).max(40.0));
    let inside = status.unwrap_or_else(|| fold.inside());
    let room = right - name.right() - 24.0;
    if room > 40.0 {
        let fitted = fit_text_width(ui.painter(), &inside, caption_font(), room);
        text_right(ui, right - 6.0, cy, &fitted, caption_font(), ink_muted());
    }
    let turn = motion::fold_turn(ui.ctx(), id);
    arrow(ui, Pos2::new(rect.right() - 24.0, cy), turn, Vec2::new(3.4, 1.7), ink_muted());
    let mut changed = false;
    if let Some(on) = switch {
        let spot = Rect::from_center_size(Pos2::new(rect.right() - 68.0, cy), Vec2::new(44.0, 26.0));
        changed = toggle_at(ui, spot, id.with("switch"), title, *on, true);
        *on ^= changed;
    }
    if hit.clicked() {
        motion::turn_fold(ui.ctx(), id);
    }
    ui.add_space(if open { 8.0 } else { 16.0 });
    motion::fold(ui, id, rect, add);
    changed
}

fn row<R>(ui: &mut Ui, title: &str, hint: &str, controls: impl FnOnce(&mut Ui) -> R) -> R {
    row_if(ui, true, title, hint, controls)
}

fn row_if<R>(
    ui: &mut Ui,
    enabled: bool,
    title: &str,
    hint: &str,
    controls: impl FnOnce(&mut Ui) -> R,
) -> R {
    row_with_icon(ui, enabled, row_icon(title), title, hint, controls)
}

fn row_with_icon<R>(
    ui: &mut Ui,
    enabled: bool,
    icon: Option<Icon>,
    title: &str,
    hint: &str,
    controls: impl FnOnce(&mut Ui) -> R,
) -> R {
    if ui.min_rect().height() > 1.0 {
        if refresh() {
            ui.add_space(18.0);
        } else {
            line(ui, 11.0);
        }
    }
    let icon = icon.filter(|_| refresh());
    let inset = if icon.is_some() { 45.0 } else { 0.0 };
    let id = Id::new(("v1_row", title));
    let size = ui.data(|d| d.get_temp::<Vec2>(id)).unwrap_or(Vec2::new(44.0, 0.0));
    let full = ui.available_width();
    let beside = full - inset - size.x - 24.0;
    let stacked = beside < 200.0;
    let text_width = if stacked { full - inset } else { beside };
    let layout = |text: &str, font: FontId, color: Color32| {
        ui.painter().layout(tr_ui(text).to_owned(), font, color, text_width)
    };
    let title_font = pick(body_font(), font(13.0, Weight::SemiBold));
    let title_text = layout(title, title_font, ink());
    let hint_text = (!hint.is_empty()).then(|| layout(hint, caption_font(), ink_muted()));
    let text_h = title_text.size().y + hint_text.as_ref().map_or(0.0, |h| h.size().y + 2.0);
    let text_h = if icon.is_some() { text_h.max(32.0) } else { text_h };
    let height = if stacked {
        text_h + 12.0 + size.y
    } else {
        text_h.max(size.y).max(40.0)
    };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(full, height), Sense::hover());
    let query = ui.data(|d| d.get_temp::<String>(find_id())).unwrap_or_default();
    if found(title, &query) {
        let mark = rect.expand2(Vec2::new(pick(10.0, 8.0), 7.0));
        ui.painter()
            .rect_filled(mark, Rounding::same(10.0), accent().soft);
        land(ui, Spot::FirstMatch, rect.top() - 24.0);
    }
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    inner.spacing_mut().item_spacing.x = 10.0;
    if !enabled {
        inner.disable();
        inner.multiply_opacity(0.75);
    }
    let top = if stacked { rect.top() } else { rect.center().y - text_h * 0.5 };
    if let Some(icon) = icon {
        let mark = Rect::from_min_size(Pos2::new(rect.left(), top + (text_h - 32.0) * 0.5), Vec2::splat(32.0));
        inner
            .painter()
            .rect_filled(mark, Rounding::same(10.0), on_card(surface_2()));
        icon_at(&inner, mark.center(), 15.0, icon, ink());
    }
    let left = rect.left() + inset;
    let lines_h = title_text.size().y + hint_text.as_ref().map_or(0.0, |h| h.size().y + 2.0);
    let top = top + (text_h - lines_h) * 0.5;
    let hint_y = top + title_text.size().y + 2.0;
    inner
        .painter()
        .galley(Pos2::new(left, top), title_text, ink());
    if let Some(text) = hint_text {
        inner
            .painter()
            .galley(Pos2::new(left, hint_y), text, ink_muted());
    }
    let area = if stacked {
        Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - size.y), rect.max)
    } else {
        rect
    };
    let shown = inner.scope_builder(
        egui::UiBuilder::new()
            .max_rect(area)
            .layout(Layout::right_to_left(Align::Center)),
        controls,
    );
    let used = shown.response.rect.size();
    if (used - size).length() > 0.5 {
        ui.data_mut(|d| d.insert_temp(id, used));
        ui.ctx().request_repaint();
    }
    shown.inner
}

fn switch_row(ui: &mut Ui, title: &str, hint: &str, on: &mut bool) -> bool {
    row(ui, title, hint, |ui| toggle(ui, title, tr_ui(title), on))
}

fn slider_row(
    ui: &mut Ui,
    title: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    text: impl Fn(f32) -> String,
) -> bool {
    let width = [*range.start(), *range.end()]
        .into_iter()
        .map(|v| text_w(ui, &text(v), label_font()) + 8.0)
        .fold(56.0, f32::max);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 20.0), Sense::hover());
    let before = *value;
    ui.add_space(2.0);
    slider(ui, title, tr_ui(title), value, range, step);
    text_right(ui, rect.right(), rect.center().y, &text(*value), label_font(), ink());
    *value != before
}

fn index_of<T: PartialEq>(all: &[T], value: T) -> usize {
    all.iter().position(|v| *v == value).unwrap_or(0)
}

pub fn custom_fps_max(cfg: &AppConfig) -> u32 {
    if cfg.codec == VideoCodec::H264 && !cfg.h264_speed_known() {
        FASTEST_UNPROBED_H264_FPS
    } else {
        MAX_FPS
    }
}

fn normalized_display_hz(hz: u32) -> u32 {
    match hz {
        59 => 60,
        119 => 120,
        143 => 144,
        164 => 165,
        179 => 180,
        239 => 240,
        other => other,
    }
}

pub fn effective_max_fps(ctx: &egui::Context, state: &RewindUiState) -> u32 {
    let codec_cap = custom_fps_max(&state.snapshot.config);
    let (hz, from_capture) = display_hz_for_ui(ctx, state);
    if from_capture && hz >= MIN_FPS {
        codec_cap.min(normalized_display_hz(hz).clamp(MIN_FPS, MAX_FPS))
    } else {
        codec_cap
    }
}

pub fn open_custom_fps_editor(ctx: &egui::Context, current_fps: u32) {
    ctx.data_mut(|d| {
        d.insert_temp(Id::new("custom_fps_edit"), Some((current_fps.to_string(), true)));
    });
}

pub fn gpu_fps_limit_for_ui(ctx: &egui::Context, state: &RewindUiState) -> Option<u32> {
    let cfg = &state.snapshot.config;
    let source = if cfg.resolution == Resolution::Native {
        let desktop_forced = state.snapshot.manual_source.as_deref() == Some("Desktop");
        if state.snapshot.active_game.is_some() && !desktop_forced {
            return None;
        }
        let from_live = state
            .recorder_monitors
            .get(cfg.desktop_monitor_index)
            .or_else(|| state.recorder_monitors.iter().find(|m| m.is_primary))
            .or_else(|| state.recorder_monitors.first())
            .map(|m| {
                let (l, t, r, b) = m.rect;
                ((r - l).max(0) as u32, (b - t).max(0) as u32)
            })
            .filter(|&(w, h)| w > 0 && h > 0);
        if let Some(dim) = from_live {
            dim
        } else {
            let cache_id = Id::new("cached_ui_monitor_sizes");
            let cached = ctx
                .data(|d| d.get_temp::<Vec<(bool, u32, u32)>>(cache_id))
                .unwrap_or_else(|| {
                    let list: Vec<(bool, u32, u32)> = rewind::win_ffi::enumerate_monitors()
                        .into_iter()
                        .filter_map(|m| {
                            let (l, t, r, b) = m.rect;
                            let (w, h) = ((r - l).max(0) as u32, (b - t).max(0) as u32);
                            (w > 0 && h > 0).then_some((m.is_primary, w, h))
                        })
                        .collect();
                    ctx.data_mut(|d| d.insert_temp(cache_id, list.clone()));
                    list
                });
            let (_, w, h) = cached
                .get(cfg.desktop_monitor_index)
                .or_else(|| cached.iter().find(|m| m.0))
                .or_else(|| cached.first())
                .copied()?;
            (w, h)
        }
    } else {
        (1920, 1080)
    };
    state
        .snapshot
        .hardware
        .max_budget_fps_for(cfg.resolution, cfg.codec, source)
        .filter(|&m| m < cfg.effective_fps())
}

pub fn display_hz_for_ui(ctx: &egui::Context, state: &RewindUiState) -> (u32, bool) {
    if state.snapshot.capture_monitor_hz > 0 {
        return (state.snapshot.capture_monitor_hz, true);
    }
    let meter_hz = ctx
        .data(|d| d.get_temp::<(f64, u32, f32, u32, bool)>(Id::new("ui_vsync_fps_meter")))
        .map(|(_, _, _, hz, _)| hz)
        .unwrap_or(0);
    if meter_hz > 0 {
        return (meter_hz, false);
    }
    let cache_id = Id::new("cached_ui_display_hz");
    if let Some(hz) = ctx.data(|d| d.get_temp::<u32>(cache_id)) {
        return (hz, false);
    }
    let hz = rewind::win_ffi::display_refresh_hz();
    ctx.data_mut(|d| d.insert_temp(cache_id, hz));
    (hz, false)
}

pub fn fit_frame_rate(cfg: &mut AppConfig, budget: u64) {
    if cfg.h264_fps_blocked() {
        cfg.set_effective_fps(FASTEST_UNPROBED_H264_FPS);
    }
    if budget == 0 || cfg.fits_encode_budget(budget) {
        return;
    }
    let mut probe = cfg.clone();
    let fallback = cfg.effective_fps().min(30);
    let picked = [120, 90, 60, 30]
        .into_iter()
        .find(|&fps| {
            probe.set_effective_fps(fps);
            !probe.h264_fps_blocked() && probe.fits_encode_budget(budget)
        })
        .unwrap_or(fallback);
    cfg.set_effective_fps(picked);
}

pub fn resolution_choices() -> Vec<(Resolution, Opt)> {
    Resolution::ALL
        .iter()
        .map(|r| (*r, opt(tr_ui(r.label()), r.sublabel().map(tr_ui), true)))
        .collect()
}

pub fn set_resolution(state: &mut RewindUiState, res: Resolution) {
    state.snapshot.config.resolution = res;
}

pub fn frame_rate_choices(ctx: &egui::Context, state: &RewindUiState) -> Vec<(FrameRate, bool)> {
    let max_fps = effective_max_fps(ctx, state);
    FrameRate::ALL
        .iter()
        .map(|fps| (*fps, fps.as_u32() <= max_fps))
        .collect()
}

pub fn set_frame_rate(state: &mut RewindUiState, fps: FrameRate) {
    state.snapshot.config.set_effective_fps(fps.as_u32());
}

fn opt(label: &str, detail: Option<&str>, enabled: bool) -> Opt {
    Opt {
        label: label.to_owned(),
        detail: detail.map(str::to_owned),
        enabled,
    }
}

fn refresh_rate(ui: &Ui, now_secs: f64) -> (String, Color32) {
    let (_, _, ui_fps, cached_hz, _) = ui
        .data(|d| d.get_temp::<(f64, u32, f32, u32, bool)>(Id::new("ui_vsync_fps_meter")))
        .unwrap_or((now_secs, 0, 0.0, 0, false));
    let (_, _, video_fps) = ui
        .data(|d| d.get_temp::<(f64, u32, f32)>(Id::new("ui_player_fps_meter")))
        .unwrap_or((now_secs, 0, 0.0));
    let hz = if cached_hz > 0 {
        cached_hz
    } else {
        rewind::win_ffi::display_refresh_hz()
    };
    if ui_fps <= 0.1 {
        return (format!("{hz} Hz · {}", tr_ui("Measuring...")), ink_muted());
    }
    let mut text = format!("{hz} Hz · UI {ui_fps:.0} fps");
    if video_fps > 0.5 {
        text += &format!(" · Video {video_fps:.0} fps");
    }
    let steady = ui_fps >= hz as f32 * 0.88;
    (text, if steady { success() } else { recorder_off() })
}

fn video(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64) -> bool {
    let mut changed = false;
    let mut retry_fps = false;
    let fps_reduced = state.snapshot.encoder_fps.is_some();
    let hw = state.snapshot.hardware.clone();
    let max_gpu_fps = gpu_fps_limit_for_ui(ui.ctx(), state);
    let (capture_hz, hz_from_capture) = display_hz_for_ui(ui.ctx(), state);
    let max_fps = effective_max_fps(ui.ctx(), state);
    let cfg = &mut state.snapshot.config;
    section_card(ui, Icon::Capture, "Quality", None, |ui| {
        row(ui, "Resolution & Frame Rate", "Synced live with the recorder pop-up", |ui| {
            let current = cfg.resolution;
            let list = || {
                Resolution::ALL
                    .iter()
                    .map(|r| opt(tr_ui(r.label()), r.sublabel().map(tr_ui), true))
                    .collect()
            };
            if let Some(i) = select(ui, "resolution", tr_ui(current.label()), None, list, |i| {
                Resolution::ALL[i] == current
            }) {
                cfg.resolution = Resolution::ALL[i];
                changed = true;
            }
            let current_fps = cfg.effective_fps();
            let edit_id = Id::new("custom_fps_edit");
            let editing = ui
                .ctx()
                .data(|d| d.get_temp::<Option<(String, bool)>>(edit_id))
                .flatten();
            if let Some((mut buf, focus)) = editing {
                let ok_clicked = button(ui, Look::Primary, NO_ICON, "OK").clicked();
                ui.add_space(4.0);
                let range_hint = format!("{MIN_FPS}–{max_fps}");
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut buf)
                        .id(edit_id.with("input"))
                        .desired_width(56.0)
                        .hint_text(range_hint),
                );
                buf.retain(|c| c.is_ascii_digit());
                buf.truncate(3);
                if focus {
                    resp.request_focus();
                }
                let cancel = (resp.has_focus() || resp.lost_focus())
                    && ui.input(|i| i.key_pressed(egui::Key::Escape));
                let enter = (resp.has_focus() || resp.lost_focus())
                    && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if cancel {
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(edit_id, Option::<(String, bool)>::None);
                    });
                } else if enter || ok_clicked {
                    if let Ok(raw) = buf.parse::<u32>() {
                        let clamped = raw.clamp(MIN_FPS, max_fps);
                        if clamped == current_fps {
                            if fps_reduced {
                                retry_fps = true;
                            }
                        } else {
                            cfg.set_effective_fps(clamped);
                            changed = true;
                        }
                    }
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(edit_id, Option::<(String, bool)>::None);
                    });
                } else {
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(edit_id, Some((buf, false)));
                    });
                }
            } else {
                let current_label = format!("{current_fps} fps");
                let is_custom = cfg.custom_fps.is_some();
                let custom_detail = cfg
                    .custom_fps
                    .map(|v| format!("{v} fps"))
                    .unwrap_or_else(|| format!("{MIN_FPS}–{max_fps}"));
                let list = || {
                    let mut opts: Vec<Opt> = FrameRate::ALL
                        .iter()
                        .map(|fps| {
                            let blocked = fps.as_u32() > max_fps;
                            let why = blocked.then(|| {
                                if fps.as_u32() > custom_fps_max(cfg) {
                                    tr_ui("Requires HEVC or AV1")
                                } else {
                                    tr_ui("Above display refresh rate")
                                }
                            });
                            opt(fps.label(), why, !blocked)
                        })
                        .collect();
                    opts.push(Opt {
                        label: tr_ui("Custom...").to_owned(),
                        detail: Some(custom_detail.clone()),
                        enabled: true,
                    });
                    opts
                };
                if let Some(i) = select(ui, "fps", &current_label, None, list, |i| {
                    if i < FrameRate::ALL.len() {
                        !is_custom && FrameRate::ALL[i].as_u32() == current_fps
                    } else {
                        is_custom
                    }
                }) {
                    if i < FrameRate::ALL.len() {
                        let picked = FrameRate::ALL[i].as_u32();
                        if picked == current_fps {
                            if fps_reduced {
                                retry_fps = true;
                            }
                        } else {
                            cfg.set_effective_fps(picked);
                            changed = true;
                        }
                    } else {
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(
                                edit_id,
                                Some((current_fps.min(max_fps).to_string(), true)),
                            );
                        });
                    }
                }
            }
        });
        if let Some(max_gpu) = max_gpu_fps {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if max_gpu >= MIN_FPS {
                    let note = tr_fill(
                        "Your GPU can record up to ~{} fps at {} with {}. Higher rates may drop frames.",
                        &[
                            &max_gpu.to_string(),
                            tr_ui(cfg.resolution.label()),
                            cfg.codec.short_name(),
                        ],
                    );
                    let use_fps = max_gpu.min(max_fps);
                    let use_lbl = tr_fill("Use {} fps", &[&use_fps.to_string()]);
                    ui.label(
                        RichText::new(note)
                            .font(caption_font())
                            .color(Color32::from_rgb(245, 190, 90)),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if button(ui, Look::OnCard, NO_ICON, &use_lbl).clicked() {
                            cfg.set_effective_fps(use_fps);
                            changed = true;
                        }
                    });
                } else {
                    let note = tr_fill(
                        "Your GPU may struggle with {} using {}. Try a lower resolution.",
                        &[tr_ui(cfg.resolution.label()), cfg.codec.short_name()],
                    );
                    ui.label(
                        RichText::new(note)
                            .font(caption_font())
                            .color(Color32::from_rgb(245, 190, 90)),
                    );
                }
            });
            ui.add_space(4.0);
        }
        if capture_hz >= MIN_FPS && cfg.effective_fps() > capture_hz + 1 {
            let note = tr_fill(
                if hz_from_capture {
                    "Your display runs at {} Hz. Higher frame rates make bigger files, not smoother clips."
                } else {
                    "This display runs at {} Hz. Higher frame rates make bigger files, not smoother clips."
                },
                &[&capture_hz.to_string()],
            );
            let match_lbl = tr_fill("Match {} Hz", &[&capture_hz.to_string()]);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(note).font(caption_font()).color(ink_muted()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if button(ui, Look::OnCard, NO_ICON, &match_lbl).clicked() {
                        cfg.set_effective_fps(capture_hz.clamp(MIN_FPS, max_fps));
                        changed = true;
                    }
                });
            });
            ui.add_space(4.0);
        }
        let stretch_hint = if cfg.resolution == Resolution::Native {
            "Stretch 4:3 or 16:10 Native captures to 16:9 inside saved clips (plays stretched everywhere)"
        } else {
            "Fixed resolution presets already output 16:9; only applies to Native resolution"
        };
        changed |= switch_row(
            ui,
            "Stretch Recording to 16:9",
            stretch_hint,
            &mut cfg.stretch_to_16_9,
        );
        let megabytes = cfg.estimated_clip_mb();
        let size_note = |ui: &mut Ui, note: String| {
            ui.add_space(6.0);
            ui.label(RichText::new(note).font(label_font()).color(ink_muted()));
        };
        if cfg.rate_control == RateControl::Cbr {
            let hint = "Higher bitrate keeps more detail and makes bigger files";
            row(ui, "CBR Bitrate Target", hint, |ui| {
                let mut v = cfg.bitrate_mbps as f32;
                if slider_row(ui, "CBR Bitrate Target", &mut v, 10.0..=80.0, 1.0, |v| {
                    format!("{v:.0} Mbps")
                }) {
                    cfg.bitrate_mbps = v as u32;
                    changed = true;
                }
                size_note(ui, format!("~{megabytes} MB"));
            });
        } else {
            let hint = "Lower QP means higher visual fidelity (~18–20 recommended)";
            row(ui, "CQP Quality Target", hint, |ui| {
                let mut v = cfg.cqp_qp as f32;
                if slider_row(ui, "CQP Quality Target", &mut v, 10.0..=28.0, 1.0, |v| {
                    format!("CQP {v:.0}")
                }) {
                    cfg.cqp_qp = v as u32;
                    changed = true;
                }
                size_note(ui, format!("~{megabytes} MB ({})", tr_ui("motion")));
                if cfg.cqp_qp < 14 {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(tr_ui("Larger files and higher replay memory use"))
                            .font(caption_font())
                            .color(Color32::from_rgb(245, 190, 90)),
                    );
                }
            });
        }
    });
    section_card(ui, Icon::Settings, "Encoder", None, |ui| {
        let hint = "Zero-copy D3D11 hardware MFT encoding with 1–2s IDR GOP";
        row(ui, "Video Codec & Container", hint, |ui| {
            let current = cfg.codec;
            let list = || {
                VideoCodec::ALL
                    .iter()
                    .map(|codec| {
                        let ok = hw.is_codec_supported(*codec);
                        let detail = if !ok {
                            Some(tr_ui("Unsupported on this GPU"))
                        } else if *codec == VideoCodec::Hevc && !hw.has_hevc_decoder {
                            Some(tr_ui("Needs HEVC Video Extensions to play back"))
                        } else {
                            None
                        };
                        opt(tr_ui(codec.label()), detail, ok)
                    })
                    .collect()
            };
            if let Some(i) = select(ui, "codec", tr_ui(current.label()), None, list, |i| {
                VideoCodec::ALL[i] == current
            }) {
                cfg.codec = VideoCodec::ALL[i];
                if cfg.h264_fps_blocked() {
                    cfg.set_effective_fps(FASTEST_UNPROBED_H264_FPS);
                }
                changed = true;
            }
            const ALL: [ContainerFormat; 2] = [ContainerFormat::Mp4, ContainerFormat::Mkv];
            let current = cfg.container;
            let list = || ALL.iter().map(|c| Opt::from(c.label())).collect();
            if let Some(i) = select(ui, "container", current.label(), None, list, |i| ALL[i] == current) {
                cfg.container = ALL[i];
                changed = true;
            }
        });
        if cfg.codec == VideoCodec::Hevc && !hw.has_hevc_decoder && hw.supports_h264 {
            let mut next = cfg.clone();
            next.codec = VideoCodec::H264;
            if next.h264_fps_blocked() {
                next.set_effective_fps(FASTEST_UNPROBED_H264_FPS);
            }
            fit_frame_rate(&mut next, hw.encode_budget_for(VideoCodec::H264));
            let mut label = tr_ui("Switch to H.264").to_owned();
            if next.effective_fps() != cfg.effective_fps() {
                label = format!("{label} ({} fps)", next.effective_fps());
            }
            let warn = "Windows needs HEVC Video Extensions to play H.265 clips. New clips in H.264 play without them.";
            row(ui, "HEVC Playback Extension Missing", warn, |ui| {
                if button(ui, Look::Primary, NO_ICON, &label).clicked() {
                    *cfg = next;
                    changed = true;
                }
            });
        }
        let hint = "CQP (~18–20) keeps fast motion sharp and static frames small";
        row(ui, "Hardware Encoder & Rate Control", hint, |ui| {
            let current = cfg.encoder_preference;
            let list = || {
                EncoderPreference::ALL
                    .iter()
                    .map(|enc| {
                        if *enc == EncoderPreference::Auto {
                            return Opt::from(tr_ui(enc.label()));
                        }
                        let ok = hw.is_encoder_supported(*enc);
                        let detail = if ok {
                            "Detected on your GPU"
                        } else {
                            "Not available on this GPU"
                        };
                        opt(enc.label(), Some(tr_ui(detail)), ok)
                    })
                    .collect()
            };
            if let Some(i) = select(ui, "encoder", tr_ui(current.label()), None, list, |i| {
                EncoderPreference::ALL[i] == current
            }) {
                cfg.encoder_preference = EncoderPreference::ALL[i];
                changed = true;
            }
            const ALL: [RateControl; 2] = [RateControl::Cqp, RateControl::Cbr];
            let current = cfg.rate_control;
            let list = || ALL.iter().map(|c| Opt::from(tr_ui(c.label()))).collect();
            if let Some(i) = select(ui, "rate", tr_ui(current.label()), None, list, |i| ALL[i] == current) {
                cfg.rate_control = ALL[i];
                changed = true;
            }
        });
    });
    changed |= colors(ui, state);
    let cfg = &mut state.snapshot.config;
    section_card(ui, Icon::AutoClipping, "Performance", None, |ui| {
        let hint = "Auto-scales playback and pauses heavy UI effects on weak GPUs or battery";
        row(ui, "Low-End / Eco Mode", hint, |ui| {
            let labels = EcoMode::ALL.map(|m| tr_ui(m.label()));
            let at = index_of(&EcoMode::ALL, cfg.eco_mode);
            if let Some(i) = options(ui, "eco", &labels, at) {
                cfg.eco_mode = EcoMode::ALL[i];
                changed = true;
            }
        });
        let hint = "Live UI frame rate matched against your active monitor refresh rate";
        row(ui, "VSync / Refresh Rate", hint, |ui| {
            let (text, color) = refresh_rate(ui, now_secs);
            ui.label(RichText::new(text).font(label_font()).color(color));
        });
    });
    if retry_fps {
        state.retry_encoder_fps(now_secs);
    }
    changed
}

pub fn color_sliders(colors: &mut ColorAdjust) -> [ColorSlider<'_>; 4] {
    [
        ("Brightness", "Makes recordings lighter or darker", &mut colors.brightness, 100.0),
        ("Contrast", "The difference between dark and bright areas", &mut colors.contrast, 100.0),
        ("Saturation", "How strong the colors are", &mut colors.saturation, 100.0),
        ("Hue", "Shifts all colors around the color wheel", &mut colors.hue, 180.0),
    ]
}

pub type ColorSlider<'a> = (&'static str, &'static str, &'a mut i32, f32);

pub fn color_value(title: &str, v: f32) -> String {
    let unit = if title == "Hue" { "°" } else { "" };
    let sign = if v > 0.0 { "+" } else { "" };
    format!("{sign}{v:.0}{unit}")
}

pub const SHARPEN_HINT: &str = "Makes edges in your clips crisper. Files can get twice as big.";

pub const COLOR_PREVIEW: (&str, &str) = (
    "Color Preview",
    "Changes new recordings only. Your screen and your old clips stay the same.",
);

fn colors(ui: &mut Ui, state: &mut RewindUiState) -> bool {
    let before = state.snapshot.config.colors;
    let before_sharpen = state.snapshot.config.capture_sharpen;
    let summary = if before.is_neutral() && before_sharpen == SharpenLevel::Off {
        tr_ui("Default").to_owned()
    } else if before.is_neutral() {
        tr_ui(before_sharpen.label()).to_owned()
    } else {
        tr_ui("Custom").to_owned()
    };
    folding(ui, Icon::Personalization, &COLOR_FOLD, Some(summary), None, |ui| card(ui, |ui| {
        let picture = state.color_preview(ui.ctx());
        let colors = &mut state.snapshot.config.colors;
        row(ui, COLOR_PREVIEW.0, COLOR_PREVIEW.1, |ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(224.0, 126.0), Sense::hover());
            let round = Rounding::same(10.0);
            ui.painter().rect_filled(rect, round, surface_2());
            if let Some(texture) = &picture {
                egui::Image::new(texture).rounding(round).paint_at(ui, rect);
            }
            ui.add_space(8.0);
            let label = tr_ui("Reset");
            let size = Vec2::new(button_w(ui, Icons::default(), label), control_h());
            let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
            let used = !colors.is_neutral();
            let hit = button_at(ui, rect, resp.id.with("reset"), Look::OnCard, Icons::default(), label, used);
            if hit.resp.clicked() {
                *colors = ColorAdjust::default();
            }
        });
        for (title, hint, value, limit) in color_sliders(colors) {
            row(ui, title, hint, |ui| {
                let mut v = *value as f32;
                if slider_row(ui, title, &mut v, -limit..=limit, 1.0, |v| color_value(title, v)) {
                    *value = v.round() as i32;
                }
            });
        }
        let cfg = &mut state.snapshot.config;
        row(ui, "Capture Sharpening (Experimental)", SHARPEN_HINT, |ui| {
            let labels = SharpenLevel::ALL.map(|l| tr_ui(l.label()));
            let at = index_of(&SharpenLevel::ALL, cfg.capture_sharpen);
            if let Some(i) = options(ui, "sharpen", &labels, at) {
                cfg.capture_sharpen = SharpenLevel::ALL[i];
            }
        });
    }));
    state.snapshot.config.colors != before || state.snapshot.config.capture_sharpen != before_sharpen
}

fn device_row(
    ui: &mut Ui,
    title: &'static str,
    hint: &str,
    source: (&str, Vec<String>),
    level: &mut u32,
    on: Option<&mut bool>,
) -> (Option<String>, bool) {
    let mut changed = false;
    let picked = row(ui, title, hint, |ui| {
        ui.spacing_mut().item_spacing.x = 24.0;
        let enabled = match on {
            Some(on) => {
                changed |= toggle(ui, title, tr_ui(title), on);
                *on
            }
            None => {
                ui.allocate_exact_size(Vec2::new(44.0, 26.0), Sense::hover());
                true
            }
        };
        if !enabled {
            ui.disable();
            ui.multiply_opacity(0.75);
        }
        changed |= volume(ui, title, tr_ui(title), level);
        let (current, list) = source;
        let names = list.clone();
        select(
            ui,
            title,
            tr_ui(current),
            Some(220.0),
            || names.iter().map(|n| Opt::from(tr_ui(n))).collect(),
            |i| list[i].eq_ignore_ascii_case(current),
        )
        .map(|i| list[i].clone())
    });
    (picked, changed)
}

pub const SOUND_VOLUME: (&str, &str) = (
    "Volume",
    "Use custom audio files and per-hotkey volumes instead of default chimes",
);

pub const TAKE_SNIP: (&str, &str) = (
    "Take Snip",
    "Only runs when triggered by its hotkey or button; exits immediately after",
);

type SoundFields = fn(&mut AppConfig) -> (&mut String, &mut u32);

const SOUNDS: [(&str, SoundCueKind, SoundFields); 6] = [
    ("Save Clip", SoundCueKind::Clip, |c| {
        (&mut c.custom_sound_clip, &mut c.custom_sound_clip_volume)
    }),
    ("Record Start", SoundCueKind::RecordStart, |c| {
        (&mut c.custom_sound_record_start, &mut c.custom_sound_record_start_volume)
    }),
    ("Record Stop", SoundCueKind::RecordStop, |c| {
        (&mut c.custom_sound_record_stop, &mut c.custom_sound_record_stop_volume)
    }),
    ("Microphone Unmute", SoundCueKind::MicUnmute, |c| {
        (&mut c.custom_sound_mic_unmute, &mut c.custom_sound_mic_unmute_volume)
    }),
    ("Microphone Mute", SoundCueKind::MicMute, |c| {
        (&mut c.custom_sound_mic_mute, &mut c.custom_sound_mic_mute_volume)
    }),
    ("Toggle Instant Replay", SoundCueKind::ToggleReplay, |c| {
        (&mut c.custom_sound_replay, &mut c.custom_sound_replay_volume)
    }),
];

fn sound_row(
    ui: &mut Ui,
    title: &str,
    kind: SoundCueKind,
    (path, level): (&mut String, &mut u32),
    master: u32,
) -> bool {
    let play = |path: &str, level: u32| {
        rewind::audio::play_sound_cue(kind, path, (level.min(100) * master.min(100) + 50) / 100);
    };
    let mut changed = false;
    row(ui, title, "", |ui| {
        ui.spacing_mut().item_spacing.x = 24.0;
        let (slot, _) = ui.allocate_exact_size(Vec2::new(44.0, control_h()), Sense::hover());
        let button = Rect::from_min_max(Pos2::new(slot.right() - control_h(), slot.top()), slot.max);
        let id = Id::new(("v1_sound", title));
        let hit = click(ui, button, id.with("play"), tr_ui("Preview sound"), true);
        ui.painter()
            .rect_filled(button, Rounding::same(pick(16.0, 9.0)), hit.fill(on_card(surface_3())));
        icon_at(ui, button.center(), 13.0, Icon::Play, ink());
        if hit.clicked() {
            play(path, *level);
        }
        tip(hit.resp, tr_ui("Preview sound"), "");
        changed |= volume(ui, title, tr_ui(title), level);

        let (rect, _) = ui.allocate_exact_size(Vec2::new(220.0, control_h()), Sense::hover());
        let hit = click(ui, rect, id.with("file"), tr_ui("Browse"), true);
        ui.painter()
            .rect_filled(rect, Rounding::same(pick(12.0, 9.0)), hit.fill(on_card(surface_3())));
        let cy = rect.center().y;
        let browse = text_right(ui, rect.right() - 14.0, cy, tr_ui("Browse"), label_font(), ink());
        let file = std::path::Path::new(path.trim())
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_owned);
        let mut room = browse.left() - rect.left() - 26.0;
        let mut reset = false;
        if file.is_some() {
            room -= 24.0;
            let r = Rect::from_center_size(Pos2::new(browse.left() - 18.0, cy), Vec2::splat(24.0));
            let hit = click(ui, r, id.with("reset"), tr_ui("Reset to default chime"), true);
            icon_at(ui, r.center(), 11.0, Icon::Close, hit.muted_to_ink());
            reset = hit.clicked();
            tip(hit.resp, tr_ui("Reset to default chime"), "");
        }
        let (name, color) = match &file {
            Some(name) => (name.as_str(), ink()),
            None => (tr_ui("Default chime"), ink_muted()),
        };
        text_fit(ui, rect.left() + 14.0, cy, name, label_font(), color, room);
        if reset {
            path.clear();
            changed = true;
        } else if hit.clicked() {
            if let Some(chosen) = pick_audio_file_dialog() {
                *path = chosen;
                changed = true;
                play(path, *level);
            }
        }
    });
    changed
}

pub(crate) fn sanitize_custom_track_name(name: &mut String) {
    let cleaned: String = name.chars().filter(|c| !c.is_control()).take(32).collect();
    if cleaned != *name {
        *name = cleaned;
    }
}

pub(crate) fn custom_track_conflict(cfg: &AppConfig, slot: usize) -> Option<String> {
    let track = cfg.custom_audio_tracks.get(slot)?;
    if !track.enabled {
        return None;
    }
    let target = track.target_app()?;
    if cfg.voice_track_enabled && exe_matches_entry(target, &cfg.voice_comms_app) {
        return Some(tr_ui("Voice / Comms Track").to_owned());
    }
    if cfg.music_track_enabled
        && !cfg.music_app.trim().eq_ignore_ascii_case("None")
        && exe_matches_entry(target, &cfg.music_app)
    {
        return Some(tr_ui("Music / Media Track").to_owned());
    }
    for (prev_idx, prev) in cfg.custom_audio_tracks.iter().take(slot).enumerate() {
        if prev.enabled
            && prev
                .target_app()
                .is_some_and(|app| exe_matches_entry(target, app))
        {
            return Some(prev.display_name(prev_idx));
        }
    }
    None
}

pub(crate) fn audio_app_choices(active_apps: &[String], current: &str) -> Vec<String> {
    let mut list = vec!["None".to_owned()];
    for app in active_apps {
        let own = ["rewind.exe", "rewind-daemon.exe"]
            .iter()
            .any(|o| app.eq_ignore_ascii_case(o));
        if !own && !list.iter().any(|a| a.eq_ignore_ascii_case(app)) {
            list.push(app.clone());
        }
    }
    let trimmed = current.trim();
    if !trimmed.is_empty()
        && !trimmed.eq_ignore_ascii_case("None")
        && !list.iter().any(|a| a.eq_ignore_ascii_case(trimmed))
    {
        list.push(trimmed.to_owned());
    }
    list
}

fn stored_app(name: String) -> String {
    if name == "None" {
        String::new()
    } else {
        name
    }
}

fn shown_app(name: &str) -> String {
    if name.trim().is_empty() {
        "None".to_owned()
    } else {
        name.to_owned()
    }
}

pub(crate) fn push_to_talk_unbound(cfg: &AppConfig) -> bool {
    cfg.mic_input_mode == MicInputMode::PushToTalk
        && rewind::win_ffi::parse_hotkey_combo(&cfg.hotkey_push_to_talk).is_none()
}

pub(crate) fn push_to_talk_shared_with(cfg: &AppConfig) -> Option<&'static str> {
    if cfg.mic_input_mode != MicInputMode::PushToTalk {
        return None;
    }
    let ptt = rewind::win_ffi::parse_hotkey_combo(&cfg.hotkey_push_to_talk)?;
    let snip_active = cfg.snip_enabled && !cfg.snip_replace_win_shift_s;
    let others = [
        ("Open / Close Rewind", cfg.hotkey_toggle_app.as_str(), true),
        ("Save Clip", cfg.hotkey_save_clip.as_str(), true),
        (
            "Second Save Clip",
            cfg.hotkey_save_clip_secondary.as_str(),
            cfg.secondary_save_hotkey().is_some(),
        ),
        ("Toggle Microphone", cfg.hotkey_toggle_mic.as_str(), true),
        ("Toggle Recording", cfg.hotkey_toggle_recording.as_str(), true),
        ("Toggle Instant Replay", cfg.hotkey_toggle_replay.as_str(), true),
        ("Snipping Tool", cfg.snip_hotkey.as_str(), snip_active),
    ];
    let plain_mouse_button = |mods: u32, vk: u32| mods & 0xF == 0 && (0x04..=0x06).contains(&vk);
    others
        .into_iter()
        .filter(|&(_, _, active)| active)
        .find(|(_, combo, _)| {
            rewind::win_ffi::parse_hotkey_combo(combo).is_some_and(|(mods, vk)| {
                (mods, vk) == ptt || (vk == ptt.1 && plain_mouse_button(mods, vk))
            })
        })
        .map(|(name, _, _)| name)
}

pub(crate) fn push_to_talk_hint(cfg: &AppConfig) -> (String, bool) {
    if cfg.mic_input_mode != MicInputMode::PushToTalk {
        return (
            tr_ui("Only works while Microphone Mode is set to Push to Talk").to_owned(),
            false,
        );
    }
    if push_to_talk_unbound(cfg) {
        return (
            tr_ui("No key set. Microphone stays silent while Push to Talk is on.").to_owned(),
            true,
        );
    }
    if let Some(other) = push_to_talk_shared_with(cfg) {
        return (
            format!("{} {}", tr_ui("Also bound to"), tr_ui(other)),
            true,
        );
    }
    (
        tr_ui("Hold this key or Mouse 3/4/5 to record your microphone").to_owned(),
        false,
    )
}

fn audio(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64) -> bool {
    let mut changed = false;
    let mut mic_toggled = None;
    let mut rebind_ptt = false;
    let outputs = state.snapshot.audio_outputs.clone();
    let inputs = state.snapshot.audio_inputs.clone();
    let active_apps = state.snapshot.active_audio_apps.clone();
    let recording_active = state.snapshot.recording_active;
    let cfg = &mut state.snapshot.config;
    section_card(ui, Icon::Audio, "Recording", None, |ui| {
        let current = cfg.game_audio_device.clone();
        let (picked, edited) = device_row(
            ui,
            "Game Audio (System Loopback)",
            "Captures default system audio without touching any game process",
            (&current, outputs),
            &mut cfg.game_audio_volume,
            None,
        );
        changed |= edited || picked.is_some();
        cfg.game_audio_device = picked.unwrap_or(current);
        let current = cfg.mic_device.clone();
        let mic_before = cfg.mic_enabled;
        let vol_before = cfg.mic_volume;
        let (picked, _edited) = device_row(
            ui,
            "Microphone Device",
            "Input microphone recorded on independent track",
            (&current, inputs),
            &mut cfg.mic_volume,
            Some(&mut cfg.mic_enabled),
        );
        if cfg.mic_enabled != mic_before {
            mic_toggled = Some(cfg.mic_enabled);
        }
        changed |= cfg.mic_volume != vol_before || picked.is_some();
        cfg.mic_device = picked.unwrap_or(current);
        let mic_on = cfg.mic_enabled;
        let mode = cfg.mic_input_mode;
        row_if(
            ui,
            mic_on,
            "Microphone Mode",
            "Record microphone continuously or only while holding a key",
            |ui| {
                let list = || {
                    MicInputMode::ALL
                        .iter()
                        .map(|m| opt(tr_ui(m.label()), None, true))
                        .collect()
                };
                if let Some(i) = select(
                    ui,
                    "mic_input_mode",
                    tr_ui(mode.label()),
                    None,
                    list,
                    |i| MicInputMode::ALL[i] == mode,
                ) {
                    cfg.mic_input_mode = MicInputMode::ALL[i];
                    changed = true;
                }
            },
        );
        let ptt_on = mic_on && cfg.mic_input_mode == MicInputMode::PushToTalk;
        let (ptt_hint, _) = push_to_talk_hint(cfg);
        row_with_icon(ui, mic_on, Some(Icon::Hotkeys), "Push to Talk", &ptt_hint, |ui| {
            rebind_ptt = hotkey_button_id(ui, "audio_ptt", "Push to Talk", &cfg.hotkey_push_to_talk);
            if ptt_on && state.snapshot.mic_ptt_active {
                let live = tr_ui("PTT Live");
                let lw = text_w(ui, live, label_font()) + 16.0;
                let (lr, _) = ui.allocate_exact_size(Vec2::new(lw, 24.0), Sense::hover());
                ui.painter()
                    .rect_filled(lr, Rounding::same(6.0), success().gamma_multiply(0.18));
                text_left(ui, lr.left() + 8.0, lr.center().y, live, label_font(), success());
            }
        });
    });
    if rebind_ptt {
        state.rebind_target = RebindTarget::PushToTalk;
    }
    if let Some(on) = mic_toggled {
        state.dispatch_ipc(IpcRequest::SetMicEnabled(on), now_secs);
    }
    let cfg = &mut state.snapshot.config;
    section_card(ui, Icon::Audio, "Tracks", None, |ui| {
        changed |= switch_row(
            ui,
            "Separate Audio Tracks",
            "Rewind Mix + isolated Game, Voice, Music, and Microphone tracks",
            &mut cfg.separate_audio_tracks,
        );
        if !cfg.separate_audio_tracks {
            return;
        }
        let current = shown_app(&cfg.voice_comms_app);
        let (picked, edited) = device_row(
            ui,
            "Voice / Comms Track",
            "Isolate Discord or comms app onto Track 3 (excluded from Game Audio)",
            (&current, audio_app_choices(&active_apps, &cfg.voice_comms_app)),
            &mut cfg.voice_audio_volume,
            Some(&mut cfg.voice_track_enabled),
        );
        changed |= edited || picked.is_some();
        if let Some(app) = picked {
            cfg.voice_comms_app = stored_app(app);
        }
        let current = shown_app(&cfg.music_app);
        let (picked, edited) = device_row(
            ui,
            "Music / Media Track",
            "Isolate music or browser onto Track 4 (excluded from Game Audio)",
            (&current, audio_app_choices(&active_apps, &cfg.music_app)),
            &mut cfg.music_audio_volume,
            Some(&mut cfg.music_track_enabled),
        );
        changed |= edited || picked.is_some();
        if let Some(app) = picked {
            cfg.music_app = stored_app(app);
        }

        let is_mkv = cfg.container == ContainerFormat::Mkv;
        let track_count = cfg.custom_audio_tracks.len().min(MAX_CUSTOM_AUDIO_TRACKS);
        let conflicts: Vec<Option<String>> = (0..track_count)
            .map(|slot| custom_track_conflict(cfg, slot))
            .collect();
        let rename_id = Id::new("v1_custom_track_renaming");
        let mut renaming = ui
            .ctx()
            .data(|d| d.get_temp::<Option<usize>>(rename_id))
            .flatten()
            .filter(|&s| s < track_count);
        let mut remove_slot: Option<usize> = None;
        for (slot, conflict) in conflicts.into_iter().enumerate() {
            if refresh() {
                ui.add_space(18.0);
            } else {
                line(ui, 11.0);
            }
            let track = &mut cfg.custom_audio_tracks[slot];
            let placeholder = CustomAudioTrack {
                name: String::new(),
                ..track.clone()
            }
            .display_name(slot);
            let label = track.display_name(slot);
            let (hint_text, hint_col) = if let Some(owner) = conflict {
                (
                    format!("{}: {owner}", tr_ui("Already used by another track (will stay silent)")),
                    Color32::from_rgb(245, 158, 11),
                )
            } else if is_mkv {
                (tr_ui("MKV keeps extra tracks in Rewind Mix only").to_owned(), ink_muted())
            } else {
                (
                    tr_ui("Isolate app onto its own audio track (excluded from Game Audio)").to_owned(),
                    ink_muted(),
                )
            };

            let icon = refresh().then_some(Icon::Audio);
            let inset = if icon.is_some() { 45.0 } else { 0.0 };
            let row_id = Id::new(("v1_custom_row", slot));
            let size = ui
                .data(|d| d.get_temp::<Vec2>(row_id))
                .unwrap_or(Vec2::new(464.0, 32.0));
            let full = ui.available_width();
            let beside = full - inset - size.x - 24.0;
            let stacked = beside < 200.0;
            let text_width = if stacked { full - inset } else { beside };
            let title_font = pick(body_font(), font(13.0, Weight::SemiBold));
            let is_renaming = renaming == Some(slot);
            let title_h = if is_renaming {
                control_h()
            } else {
                ui.painter()
                    .layout_no_wrap(label.clone(), title_font.clone(), ink())
                    .size()
                    .y
            };
            let hint_galley = ui
                .painter()
                .layout(hint_text, caption_font(), hint_col, text_width.max(80.0));
            let lines_h = title_h + hint_galley.size().y + 2.0;
            let text_h = if icon.is_some() { lines_h.max(32.0) } else { lines_h };
            let height = if stacked {
                text_h + 12.0 + size.y
            } else {
                text_h.max(size.y)
            };
            let (rect, _) = ui.allocate_exact_size(Vec2::new(full, height), Sense::hover());

            let top_block = if stacked {
                rect.top()
            } else {
                rect.center().y - text_h * 0.5
            };
            if let Some(icon) = icon {
                let mark = Rect::from_min_size(
                    Pos2::new(rect.left(), top_block + (text_h - 32.0) * 0.5),
                    Vec2::splat(32.0),
                );
                ui.painter()
                    .rect_filled(mark, Rounding::same(10.0), on_card(surface_2()));
                icon_at(ui, mark.center(), 15.0, icon, ink());
            }

            let left = rect.left() + inset;
            let top = top_block + (text_h - lines_h) * 0.5;
            let hint_y = top + title_h + 2.0;
            if is_renaming {
                let input_id = Id::new(("v1_custom_track_name", slot));
                let input_w = (text_width - 28.0).clamp(100.0, 210.0);
                let input_rect = Rect::from_min_size(Pos2::new(left, top), Vec2::new(input_w, title_h));
                let mut input_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(input_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                let resp = text_field(
                    &mut input_ui,
                    input_id,
                    input_w,
                    &mut track.name,
                    &placeholder,
                    false,
                );
                if resp.changed() {
                    sanitize_custom_track_name(&mut track.name);
                    changed = true;
                }
                if !resp.has_focus() {
                    renaming = None;
                }
                let ok_rect = Rect::from_center_size(
                    Pos2::new(input_rect.right() + 14.0, input_rect.center().y),
                    Vec2::splat(20.0),
                );
                let ok_hit = click(ui, ok_rect, Id::new(("v1_custom_track_ok", slot)), tr_ui("Save"), true);
                if ok_hit.hover > 0.01 {
                    ui.painter().rect_filled(ok_rect, Rounding::same(6.0), ok_hit.fill(on_card(surface_2())));
                }
                icon_at(ui, ok_rect.center(), 12.0, Icon::Check, ok_hit.muted_to_ink());
                if ok_hit.clicked() {
                    renaming = None;
                }
            } else {
                let title_cy = top + title_h * 0.5;
                let max_title_w = (text_width - 48.0).max(40.0);
                let title_rect = text_fit(ui, left, title_cy, &label, title_font, ink(), max_title_w);
                let edit_rect = Rect::from_center_size(
                    Pos2::new(title_rect.right() + 14.0, title_cy),
                    Vec2::splat(20.0),
                );
                let edit_hit = click(
                    ui,
                    edit_rect,
                    Id::new(("v1_custom_track_edit", slot)),
                    tr_ui("Rename track"),
                    true,
                );
                if edit_hit.hover > 0.01 {
                    ui.painter().rect_filled(edit_rect, Rounding::same(6.0), edit_hit.fill(on_card(surface_2())));
                }
                icon_at(ui, edit_rect.center(), 12.0, Icon::Edit, edit_hit.muted_to_ink());
                if edit_hit.clicked() {
                    renaming = Some(slot);
                    ui.ctx().memory_mut(|m| m.request_focus(Id::new(("v1_custom_track_name", slot))));
                }
                tip(edit_hit.resp, tr_ui("Rename track"), "");

                let can_remove = !recording_active;
                let del_rect = Rect::from_center_size(
                    Pos2::new(edit_rect.right() + 12.0, title_cy),
                    Vec2::splat(20.0),
                );
                let del_tip = if can_remove {
                    tr_ui("Remove track")
                } else {
                    tr_ui("Stop recording to remove track")
                };
                let del_hit = click(
                    ui,
                    del_rect,
                    Id::new(("v1_custom_track_remove", slot)),
                    del_tip,
                    can_remove,
                );
                if del_hit.hover > 0.01 && can_remove {
                    ui.painter().rect_filled(del_rect, Rounding::same(6.0), del_hit.fill(on_card(surface_2())));
                }
                let del_col = if !can_remove {
                    ink_muted().gamma_multiply(0.35)
                } else if del_hit.hover > 0.01 {
                    danger()
                } else {
                    ink_muted()
                };
                icon_at(ui, del_rect.center(), 12.0, Icon::Trash, del_col);
                if del_hit.clicked() && can_remove {
                    remove_slot = Some(slot);
                }
                tip(del_hit.resp, del_tip, "");
            }

            ui.painter()
                .galley(Pos2::new(left, hint_y), hint_galley, hint_col);

            let area = if stacked {
                Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - size.y), rect.max)
            } else {
                rect
            };
            let mut controls_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(area)
                    .layout(Layout::right_to_left(Align::Center)),
            );
            let shown = controls_ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(area)
                    .layout(Layout::right_to_left(Align::Center)),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 24.0;
                    if toggle(ui, &format!("v1_custom_track_on_{slot}"), &label, &mut track.enabled) {
                        changed = true;
                    }
                    if !track.enabled {
                        ui.disable();
                        ui.multiply_opacity(0.75);
                    }
                    if volume(ui, &format!("v1_custom_track_vol_{slot}"), &label, &mut track.volume) {
                        track.volume = track.volume.min(100);
                        changed = true;
                    }
                    let current = shown_app(&track.app);
                    let list = audio_app_choices(&active_apps, &track.app);
                    let names = list.clone();
                    if let Some(i) = select(
                        ui,
                        &format!("v1_custom_track_app_{slot}"),
                        tr_ui(&current),
                        Some(220.0),
                        || names.iter().map(|n| Opt::from(tr_ui(n))).collect(),
                        |i| list[i].eq_ignore_ascii_case(&current),
                    ) {
                        track.app = stored_app(list[i].clone());
                        changed = true;
                    }
                },
            );
            let used = shown.response.rect.size();
            if (used - size).length() > 0.5 {
                ui.data_mut(|d| d.insert_temp(row_id, used));
                ui.ctx().request_repaint();
            }
        }
        if let Some(slot) = remove_slot {
            if slot < cfg.custom_audio_tracks.len() {
                cfg.custom_audio_tracks.remove(slot);
                renaming = None;
                changed = true;
            }
        }
        ui.ctx().data_mut(|d| d.insert_temp(rename_id, renaming));
        let can_add = cfg.custom_audio_tracks.len() < MAX_CUSTOM_AUDIO_TRACKS;
        row(
            ui,
            "Custom Audio Tracks",
            "Add up to 4 extra app tracks (~11 MB/min RAM each while playing)",
            |ui| {
                let label = tr_ui("Add Track");
                let size = Vec2::new(button_w(ui, NO_ICON, label), control_h());
                let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
                let look = if can_add { Look::Primary } else { Look::OnCard };
                let hit = button_at(ui, rect, resp.id.with("add_track"), look, NO_ICON, label, can_add);
                if hit.clicked() && can_add {
                    cfg.custom_audio_tracks.push(CustomAudioTrack::default());
                    changed = true;
                }
                if !can_add {
                    tip(hit.resp, tr_ui("Maximum 4 custom audio tracks"), "");
                }
            },
        );
    });
    let mut on = cfg.custom_keybind_sounds_enabled;
    let sound_status = if on {
        format!("{}%", cfg.custom_sound_master_volume)
    } else {
        tr_ui("Off").to_owned()
    };
    let switched = folding(ui, Icon::Audio, &SOUND_FOLD, Some(sound_status), Some(&mut on), |ui| card(ui, |ui| {
        ui.add_enabled_ui(cfg.custom_keybind_sounds_enabled, |ui| {
            let (title, hint) = SOUND_VOLUME;
            changed |= row(ui, title, hint, |ui| {
                volume(ui, title, tr_ui(title), &mut cfg.custom_sound_master_volume)
            });
            for (title, kind, fields) in SOUNDS {
                let master = cfg.custom_sound_master_volume;
                changed |= sound_row(ui, title, kind, fields(cfg), master);
            }
        });
    }));
    cfg.custom_keybind_sounds_enabled = on;
    changed |= switched;
    section_card(ui, Icon::Folder, "Troubleshooting", None, |ui| {
        let hint = "Logs WASAPI endpoints, formats, and packet stats to audio_diag.log";
        row(ui, "Audio Diagnostics Log", hint, |ui| {
            if button(ui, Look::OnCard, NO_ICON, tr_ui("Open Audio Log")).clicked() {
                let path = rewind::audio::audio_diag_log_path();
                if !path.exists() {
                    rewind::audio::log_audio_diag("audio_diag.log opened from Settings");
                }
                rewind::win_ffi::reveal_in_explorer(&path.to_string_lossy());
            }
        });
    });
    changed
}

fn put_entry(raw: &str, list: &mut Vec<String>, other: &mut Vec<String>) -> bool {
    let entry = normalize_game_entry(raw);
    if entry.is_empty() {
        return false;
    }
    let known = other.len() + list.len();
    other.retain(|x| !x.eq_ignore_ascii_case(&entry));
    if !list.iter().any(|x| x.eq_ignore_ascii_case(&entry)) {
        list.push(entry);
        return true;
    }
    known != other.len() + list.len()
}

fn exe_list(ui: &mut Ui, state: &mut RewindUiState, recognized: bool) -> bool {
    let (title, hint, field_hint, add_label) = if recognized {
        (
            "Recognized Game Executables",
            "Always treat windows matching these .exe or game names as capturable games",
            "Game.exe or title...",
            "Add",
        )
    } else {
        (
            "Ignored Executables & Apps",
            "Exclude false-positive windows (e.g. Yapfast.exe) from Auto game detection",
            "App.exe (e.g. Yapfast.exe)...",
            "Ignore",
        )
    };
    let active = state.snapshot.active_game.clone();
    let apps = state.running_window_apps.clone();
    let cfg = &mut state.snapshot.config;
    let (input, list, other) = if recognized {
        (&mut state.custom_game_input, &mut cfg.custom_games, &mut cfg.ignored_games)
    } else {
        (&mut state.ignored_game_input, &mut cfg.ignored_games, &mut cfg.custom_games)
    };
    let has = |list: &[String], exe: &str| {
        let entry = normalize_game_entry(exe);
        list.iter().any(|x| x.eq_ignore_ascii_case(&entry))
    };
    let mut changed = false;
    let mut opened = false;
    row(ui, title, hint, |ui| {
        let count = if list.is_empty() {
            tr_ui("None").to_owned()
        } else {
            list.len().to_string()
        };
        ui.label(RichText::new(count).font(label_font()).color(ink_muted()));
    });
    ui.add_space(12.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
        let field = text_field(ui, Id::new(title), 320.0, input, tr_ui(field_hint), false);
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let add = button(ui, Look::Primary, NO_ICON, tr_ui(add_label)).clicked();
        if (add || enter) && !input.trim().is_empty() {
            changed |= put_entry(input, list, other);
            input.clear();
        }
        ui.label(RichText::new(tr_ui("or")).font(caption_font()).color(ink_muted()));
        let id = Id::new(("v1_select", title));
        let was_open = popup_open(ui.ctx(), id);
        let details = || {
            apps.iter()
                .map(|app| {
                    let is_active = active.as_deref().is_some_and(|g| {
                        g.eq_ignore_ascii_case(&app.exe_name)
                            || g.eq_ignore_ascii_case(&app.window_title)
                    });
                    let note = if is_active {
                        Some("Active")
                    } else if has(other, &app.exe_name) {
                        Some(if recognized { "In Ignored" } else { "In Recognized" })
                    } else {
                        None
                    };
                    let detail = match note {
                        Some(note) => format!("{} · {}", app.exe_name, tr_ui(note)),
                        None => app.exe_name.clone(),
                    };
                    opt(&app.window_title, Some(&detail), true)
                })
                .collect()
        };
        let picked = select(ui, title, tr_ui("Running apps"), None, details, |i| {
            has(list, &apps[i].exe_name)
        });
        opened = !was_open && popup_open(ui.ctx(), id);
        if let Some(i) = picked {
            let exe = &apps[i].exe_name;
            if has(list, exe) {
                let entry = normalize_game_entry(exe);
                list.retain(|x| !x.eq_ignore_ascii_case(&entry));
                changed = true;
            } else {
                changed |= put_entry(exe, list, other);
            }
        }
        if button(ui, Look::OnCard, NO_ICON, tr_ui("Browse .exe...")).clicked() {
            if let Some(chosen) = pick_exe_file_dialog() {
                changed |= put_entry(&chosen, list, other);
            }
        }
    });
    if !list.is_empty() {
        ui.add_space(12.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(8.0);
            let mut removed = None;
            for (i, name) in list.iter().enumerate() {
                let label = fit_text_width(ui.painter(), name, caption_font(), 300.0);
                let w = text_w(ui, &label, caption_font()) + 42.0;
                let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
                let remove = format!("{} {name}", tr_ui("Remove"));
                let hit = click(ui, rect, Id::new((title, name)), &remove, true);
                ui.painter()
                    .rect_filled(rect, Rounding::same(pick(15.0, 9.0)), hit.fill(on_card(surface_3())));
                let cy = rect.center().y;
                text_left(ui, rect.left() + 12.0, cy, &label, caption_font(), ink());
                let x = Pos2::new(rect.right() - 15.5, cy);
                icon_at(ui, x, 9.0, Icon::Close, hit.muted_to_ink());
                if hit.clicked() {
                    removed = Some(i);
                }
            }
            if let Some(i) = removed {
                list.remove(i);
                changed = true;
            }
        });
    }
    if opened {
        state.running_window_apps = rewind::game_detector::enumerate_running_window_apps();
    }
    changed
}

fn clips(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64) -> bool {
    let mut changed = false;
    let voice = state.snapshot.voice_trigger_status.clone();
    let cfg = &mut state.snapshot.config;
    section_card(ui, Icon::Clipping, "Saving clips", None, |ui| {
        let hint = "How much gameplay is saved when you press the clip hotkey";
        row(ui, "Clip Length", hint, |ui| {
            let current = cfg.clip_length;
            let list = || ClipLength::ALL.iter().map(|l| Opt::from(tr_ui(l.settings_label()))).collect();
            if let Some(i) = select(ui, "clip_length", tr_ui(current.settings_label()), None, list, |i| {
                ClipLength::ALL[i] == current
            }) {
                cfg.clip_length = ClipLength::ALL[i];
                changed = true;
            }
        });
        let hint = "Keep recording 5–15 seconds after pressing the clip hotkey";
        row(ui, "Post-Clip Tail (Instant)", hint, |ui| {
            const TAILS: [u32; 4] = [0, 5, 10, 15];
            let label = |secs: u32| {
                if secs == 0 {
                    tr_ui("Instant (0s)").to_owned()
                } else {
                    format!("+{secs} {}", tr_ui("seconds"))
                }
            };
            let current = cfg.clip_post_buffer_secs;
            let list = || TAILS.iter().map(|t| Opt::from(label(*t))).collect();
            if let Some(i) = select(ui, "tail", &label(current), None, list, |i| TAILS[i] == current) {
                cfg.clip_post_buffer_secs = TAILS[i];
                changed = true;
            }
        });
        changed |= switch_row(
            ui,
            "Allow Overlapping Clips",
            "Keep the full clip length even if you clip again right after",
            &mut cfg.allow_overlapping_clips,
        );
        let title = "Voice Clip Trigger (\"Rewind, clip that\")";
        row(ui, title, "Say \"Rewind, clip that\" or \"Rewind, clip it\"", |ui| {
            changed |= toggle(ui, title, tr_ui(title), &mut cfg.voice_clip_enabled);
            if cfg.voice_clip_enabled {
                let status = tr_ui(voice.as_deref().unwrap_or("Listening"));
                ui.label(RichText::new(status).font(caption_font()).color(ink_muted()));
            }
        });
    });
    let cfg = &mut state.snapshot.config;
    section_card(ui, Icon::Edit, "Playback & Editing", None, |ui| {
        if switch_row(
            ui,
            "Clip Editor",
            "Show Edit mode in the clip player (split clips, cut segments, mute audio tracks)",
            &mut cfg.clip_editor_enabled,
        ) {
            changed = true;
            state.modal_editor_open &= cfg.clip_editor_enabled;
        }
        let hint = "Keep clips in their native aspect ratio or stretch them to 16:9 in the player";
        row(ui, "Clip Aspect Ratio", hint, |ui| {
            let labels = [tr_ui("Keep Original"), tr_ui("Stretch 16:9")];
            if let Some(i) = options(ui, "aspect", &labels, usize::from(cfg.stretch_clips_16_9)) {
                cfg.stretch_clips_16_9 = i == 1;
                changed = true;
            }
        });
    });
    changed |= storage(ui, state, now_secs);
    changed |= snipping(ui, state, now_secs);
    changed
}

fn auto_clip(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64) -> bool {
    let mut changed = false;
    let mut auto_clip_toggled = None;
    let replay_on = state.snapshot.replay_on;
    let recording_active = state.snapshot.recording_active;
    let status = state.snapshot.auto_clip_status.clone();
    let diag = state.snapshot.auto_clip_diag.clone().unwrap_or_default();
    let total_lists =
        state.snapshot.config.custom_games.len() + state.snapshot.config.ignored_games.len();
    let games_summary = if total_lists == 0 {
        tr_ui("None").to_owned()
    } else {
        total_lists.to_string()
    };
    section_card(ui, Icon::Games, "Game Detection", Some(SettingsCategory::Games), |ui| {
        changed |= switch_row(
            ui,
            "Auto-Switch to Game Capture",
            "Switch from Desktop capture to game capture when a game launches",
            &mut state.snapshot.config.auto_switch_to_game,
        );
        let jump = ui.data(|d| d.get_temp::<Jump>(jump_id()));
        if jump.is_some_and(|j| j.to == Spot::Section(SettingsCategory::Games)) {
            motion::open_fold(ui.ctx(), GAMES_FOLD.id());
        }
        inset_fold(ui, Icon::Games, &GAMES_FOLD, Some(games_summary), |ui| {
            changed |= exe_list(ui, state, true);
            line(ui, 12.0);
            changed |= exe_list(ui, state, false);
        });
    });
    let cfg = &mut state.snapshot.config.auto_clip;
    section_card(ui, Icon::Scissors, "When to clip", None, |ui| {
        let title = "Enable Auto Clip";
        let hint = "Save clips by themselves when something happens in your game";
        row(ui, title, hint, |ui| {
            if toggle(ui, title, tr_ui(title), &mut cfg.enabled) {
                auto_clip_toggled = Some(cfg.enabled);
            }
            if !cfg.enabled {
                return;
            }
            let watching = cfg.watching(replay_on, recording_active);
            let (text, color) = match status.as_deref() {
                _ if !watching => (
                    tr_ui(if cfg.mark_only {
                        "Paused, replay and recording are off"
                    } else {
                        "Paused, the recorder is off"
                    })
                    .to_owned(),
                    recorder_off(),
                ),
                Some(s) if s.starts_with("Auto clip failed") => (s.to_owned(), danger()),
                Some(s) if s.starts_with("Triggered") => (tr_ui(s).to_owned(), success()),
                Some(s) if s.starts_with("Marking kills") => (
                    rewind::i18n::translate_auto_clip_status(ui_lang(), s),
                    success(),
                ),
                Some(s)
                    if s.starts_with("No kill marks")
                        || s.starts_with("Paused for")
                        || s.starts_with("Coming soon") =>
                {
                    (
                        rewind::i18n::translate_auto_clip_status(ui_lang(), s),
                        ink_muted(),
                    )
                }
                Some(s) if s == "Waiting for game" => (tr_ui(s).to_owned(), success()),
                _ => (tr_ui("Ready, waiting for triggers").to_owned(), success()),
            };
            ui.add_space(6.0);
            let label = ui.label(RichText::new(text).font(caption_font()).color(ink_muted()));
            let dot = Pos2::new(label.rect.left() - 12.0, label.rect.center().y);
            ui.painter().circle_filled(dot, 4.0, color);
            ui.add_space(6.0);
            if !diag.is_empty() {
                tip(label, tr_ui("Last check"), &diag);
            }
        });
        changed |= switch_row(
            ui,
            "Mark Kills Only (Don't Auto-Save)",
            "Add kill markers to your manual clips and recordings without saving clips automatically",
            &mut cfg.mark_only,
        );
        let title = "Loud Moment Detection (Any Game)";
        let hint = "Save a clip when game or mic volume suddenly spikes";
        changed |= row_if(ui, !cfg.mark_only, title, hint, |ui| {
            toggle(ui, title, tr_ui(title), &mut cfg.audio_spike_enabled)
        });
        if cfg.audio_spike_enabled {
            row_if(ui, !cfg.mark_only, "Loud Moment Sensitivity", cfg.sensitivity.description(), |ui| {
                let labels = AutoClipSensitivity::ALL.map(|s| tr_ui(s.label()));
                let at = index_of(&AutoClipSensitivity::ALL, cfg.sensitivity);
                if let Some(i) = options(ui, "sensitivity", &labels, at) {
                    cfg.sensitivity = AutoClipSensitivity::ALL[i];
                    changed = true;
                }
            });
        }
        changed |= switch_row(
            ui,
            "Counter-Strike 2 & Dota 2",
            "Uses Valve's official local game events",
            &mut cfg.cs2_gsi_enabled,
        );
        changed |= switch_row(
            ui,
            "League of Legends",
            "Uses Riot's official local game events",
            &mut cfg.lol_live_enabled,
        );
        let kill_choices = [
            tr_ui("Every Kill (1+)"),
            tr_ui("Double Kill (2+)"),
            tr_ui("Triple Kill (3+)"),
            tr_ui("4K (4+)"),
            tr_ui("Ace (5+)"),
        ];
        let cur_min_k = (cfg.min_kills_to_clip.clamp(1, 5) - 1) as usize;
        row(
            ui,
            "Minimum Kills to Clip",
            "Only save kill clips when you reach at least this many kills in one burst",
            |ui| {
                if let Some(i) = options(ui, "auto_clip_min_kills", &kill_choices, cur_min_k) {
                    cfg.min_kills_to_clip = (i as u8) + 1;
                    changed = true;
                }
            },
        );
        let timing_summary = format!("{}s · {}s", cfg.merge_window_secs, cfg.cooldown_secs);
        inset_fold(ui, Icon::Clock, &TIMING_FOLD, Some(timing_summary), |ui| {
            let seconds = |v: f32| format!("{v:.0}s");
            let title = "Combine Nearby Moments";
            row(ui, title, "Moments this close together become one clip", |ui| {
                let mut v = cfg.merge_window_secs as f32;
                if slider_row(ui, title, &mut v, 3.0..=60.0, 1.0, seconds) {
                    cfg.merge_window_secs = v as u32;
                    changed = true;
                }
            });
            let title = "Wait Between Clips";
            row(ui, title, "Pause before the next clip is saved", |ui| {
                let mut v = cfg.cooldown_secs as f32;
                if slider_row(ui, title, &mut v, 5.0..=120.0, 1.0, seconds) {
                    cfg.cooldown_secs = v as u32;
                    changed = true;
                }
            });
        });
    });
    if let Some(on) = auto_clip_toggled {
        state.dispatch_ipc(IpcRequest::SetAutoClipEnabled(on), now_secs);
    }
    ui.add_space(10.0);
    let (head, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), pick(64.0, 58.0)), Sense::hover());
    let search = Rect::from_min_size(
        Pos2::new(head.right() - 240.0, head.top() + 6.0),
        Vec2::new(240.0, control_h()),
    );
    let room = search.left() - head.left() - 20.0;
    let title_font = font(14.0, Weight::SemiBold);
    let title = tr_ui("What gets clipped");
    text_fit(ui, head.left() + 2.0, head.top() + 13.0, title, title_font, ink(), room);
    let text = tr_ui("Pick the moments you want for each game. Click one to turn it on or off.");
    text_fit(ui, head.left() + 2.0, head.top() + 34.0, text, label_font(), ink_muted(), room);
    search_field(
        ui,
        search,
        Id::new("v1_auto_clip_search"),
        &mut state.auto_clip_game_search,
        tr_ui("Search Games"),
        10.0,
        glass(surface_1()),
    );

    let query = state.auto_clip_game_search.trim().to_lowercase();
    let mut games: Vec<&AutoClipGameSpec> = AUTO_CLIP_GAMES
        .iter()
        .filter(|g| {
            query.is_empty()
                || g.name.to_lowercase().contains(&query)
                || g.events
                    .iter()
                    .any(|e| rewind::i18n::tr_search(ui_lang(), e.label).to_lowercase().contains(&query))
        })
        .collect();
    games.sort_by_key(|g| g.coming_soon());
    if games.is_empty() {
        ui.add_space(16.0);
        ui.label(RichText::new(tr_ui("No matching games")).font(body_font()).color(ink_muted()));
    }
    let cols = if ui.available_width() < 800.0 { 1 } else { 2 };
    let w = (ui.available_width() - 12.0 * (cols - 1) as f32) / cols as f32;
    for pair in games.chunks(cols) {
        let rows = pair.iter().map(|g| g.events.len().div_ceil(2)).max().unwrap_or(0);
        let h = 80.0 + rows as f32 * 52.0;
        let (area, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
        for (i, game) in pair.iter().enumerate() {
            let rect = Rect::from_min_size(
                Pos2::new(area.left() + i as f32 * (w + 12.0), area.top()),
                Vec2::new(w, h),
            );
            changed |= game_rules(ui, state, rect, game);
        }
        ui.add_space(12.0);
    }
    changed
}

fn game_rules(ui: &mut Ui, state: &mut RewindUiState, rect: Rect, game: &AutoClipGameSpec) -> bool {
    let id = Id::new(("v1_rules", game.id));
    let soon = game.coming_soon();
    let mut rule = state.snapshot.config.auto_clip.rule_for_game(game.id);
    let mut changed = false;
    ui.painter().rect_filled(rect, Rounding::same(15.0), glass(surface_1()));
    let icon = Rect::from_min_size(rect.min + Vec2::splat(16.0), Vec2::splat(40.0));
    game_icon(ui, state, icon, game.name, 10.0);
    let x = icon.right() + 14.0;
    let room = rect.right() - 76.0 - x;
    let color = if soon { ink_muted() } else { ink() };
    text_fit(ui, x, rect.top() + 26.5, game.name, body_font(), color, room);
    let auto = &state.snapshot.config.auto_clip;
    let active = state.snapshot.active_game.as_deref();
    let watching = auto.watching(state.snapshot.replay_on, state.snapshot.recording_active);
    let active_match =
        watching && active.is_some_and(|name| AutoClipConfig::match_game_id(name) == Some(game.id));
    let sources = if active_match {
        auto_clip_sources(auto, active)
    } else {
        Vec::new()
    };
    let (source, color) = if soon {
        (tr_ui("Coming soon").to_owned(), ink_muted())
    } else if active_match && auto.mark_only {
        if active.is_some_and(|name| rewind::auto_clip::kill_marks_possible(auto, name)) {
            (
                rewind::i18n::translate_auto_clip_status(
                    ui_lang(),
                    &format!("Marking kills ({})", game.name),
                ),
                success(),
            )
        } else {
            (
                rewind::i18n::translate_auto_clip_status(
                    ui_lang(),
                    &format!("No kill marks for {}", game.name),
                ),
                ink_muted(),
            )
        }
    } else if !sources.is_empty() {
        (format!("{}: {}", tr_ui("Listening"), sources.join(", ")), success())
    } else {
        let kind = match game.source_kind {
            "GSI" | "Live API" => "Official Game Events",
            "Logs" => "Game Log Files",
            "Screen" => "Screen Detection",
            _ => "Audio Highlights",
        };
        (tr_ui(kind).to_owned(), ink_muted())
    };
    text_fit(ui, x, rect.top() + 47.0, &source, caption_font(), color, room);
    let switch = Rect::from_center_size(
        Pos2::new(rect.right() - 38.0, icon.center().y),
        Vec2::new(44.0, 26.0),
    );
    if toggle_at(ui, switch, id, game.name, rule.enabled && !soon, !soon) {
        rule.enabled = !rule.enabled;
        changed = true;
    }
    let cell_w = (rect.width() - 38.0) * 0.5;
    for (i, event) in game.events.iter().enumerate() {
        let cell = Rect::from_min_size(
            rect.min
                + Vec2::new(
                    16.0 + (i % 2) as f32 * (cell_w + 6.0),
                    72.0 + (i / 2) as f32 * 52.0,
                ),
            Vec2::new(cell_w, 44.0),
        );
        let on = event.flag.is_some_and(|f| f.get(&rule));
        let usable = event.flag.is_some() && rule.enabled && !soon;
        let dim = if usable { 1.0 } else { 0.4 };
        let hit = click(ui, cell, id.with(i), tr_ui(event.label), usable);
        hit.resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Checkbox, usable, on, tr_ui(event.label))
        });
        let t = ui.ctx().animate_bool_with_time(id.with((i, "on")), on, HOVER_SECS);
        ui.painter()
            .rect_filled(cell, Rounding::same(12.0), hit.fill(on_card(surface_3())).gamma_multiply(dim));
        let cy = cell.center().y;
        ui.scope(|ui| {
            ui.set_opacity(dim);
            check_box(ui, Pos2::new(cell.left() + 23.0, cy), t);
        });
        let color = lerp_color(ink_muted(), ink(), t.max(hit.hover)).gamma_multiply(dim);
        let mut room = cell.width() - 53.0;
        if event.flag.is_none() && !soon {
            let soon = text_right(ui, cell.right() - 12.0, cy, tr_ui("Soon"), micro_font(), ink_muted());
            room = soon.left() - cell.left() - 51.0;
        }
        text_fit(ui, cell.left() + 43.0, cy, tr_ui(event.label), label_font(), color, room);
        if let (true, Some(flag)) = (hit.clicked(), event.flag) {
            flag.set(&mut rule, !on);
            if flag == AutoClipRuleFlag::ScreenKills {
                state.snapshot.config.auto_clip.screen_detection_enabled = !on;
            }
            changed = true;
        }
    }
    if changed {
        state.snapshot.config.auto_clip.set_rule_for_game(rule);
    }
    changed
}

fn hotkey_button(ui: &mut Ui, title: &str, combo: &str) -> bool {
    hotkey_button_id(ui, title, title, combo)
}

fn hotkey_button_id(ui: &mut Ui, id_key: &str, title: &str, combo: &str) -> bool {
    let shortcut=crate::ui::pad::shortcut(ui.ctx(),title,false);
    let keys = key_labels(combo);
    let text = if let Some(s)=shortcut {s.label()} else if keys.is_empty() {
        tr_ui("None").to_owned()
    } else {
        keys.join(" + ")
    };
    let size = Vec2::new(138.0, 32.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let name = format!("{}: {text}", tr_ui(title));
    #[cfg(test)]
    ui.data_mut(|d|d.insert_temp(Id::new(("shortcut_test",title)),(rect,text.clone())));
    let hit = click(ui, rect, Id::new(("v1_hotkey", id_key)), &name, true);
    ui.painter().rect(
        rect,
        Rounding::same(pick(10.0, 9.0)),
        hit.fill(pick(canvas(), surface_2())),
        pick(Stroke::new(1.0_f32, hairline()), Stroke::NONE),
    );
    let color = if keys.is_empty() { ink_muted() } else { ink() };
    if let Some(s)=shortcut.filter(|s|s.combo.mask()!=0) {
        s.paint(ui,rect.center());
    } else {
        let shown=fit_text_width(ui.painter(),&text,label_font(),rect.width()-12.0);
        text_left(ui, rect.center().x-text_w(ui,&shown,label_font())*0.5, rect.center().y, &shown, label_font(), color);
    }
    let clicked = hit.clicked();
    if shortcut.is_none() {
        tip(hit.resp, tr_ui("Click to change"), "");
    }
    clicked
}

pub(crate) const SECONDARY_CLIP_LENGTHS: [(u32, &str); 8] = [
    (5, "5 seconds"),
    (10, "10 seconds"),
    (15, "15 seconds"),
    (30, "30 seconds"),
    (60, "1 minute"),
    (120, "2 minutes"),
    (180, "3 minutes"),
    (300, "5 minutes"),
];

pub(crate) fn secondary_clip_length_label(secs: u32) -> String {
    if let Some((_, lbl)) = SECONDARY_CLIP_LENGTHS.iter().find(|&&(s, _)| s == secs) {
        tr_ui(lbl).to_owned()
    } else {
        format!("{secs}s")
    }
}

pub(crate) fn secondary_save_clip_hint(cfg: &AppConfig) -> (String, bool) {
    let Some(sec) = rewind::win_ffi::parse_hotkey_combo(&cfg.hotkey_save_clip_secondary) else {
        return (
            tr_ui("Optional second hotkey with its own clip length").to_owned(),
            false,
        );
    };
    let snip_active = cfg.snip_enabled && !cfg.snip_replace_win_shift_s;
    let ptt_active = cfg.mic_input_mode == MicInputMode::PushToTalk;
    let others = [
        ("Open / Close Rewind", cfg.hotkey_toggle_app.as_str(), true),
        ("Save Clip", cfg.hotkey_save_clip.as_str(), true),
        ("Toggle Recording", cfg.hotkey_toggle_recording.as_str(), true),
        ("Toggle Instant Replay", cfg.hotkey_toggle_replay.as_str(), true),
        ("Toggle Microphone", cfg.hotkey_toggle_mic.as_str(), true),
        ("Push to Talk", cfg.hotkey_push_to_talk.as_str(), ptt_active),
        ("Snipping Tool", cfg.snip_hotkey.as_str(), snip_active),
    ];
    if let Some((other, _, _)) = others
        .into_iter()
        .filter(|&(_, _, active)| active)
        .find(|(_, combo, _)| rewind::win_ffi::parse_hotkey_combo(combo) == Some(sec))
    {
        return (
            format!("{} {}", tr_ui("Also bound to"), tr_ui(other)),
            true,
        );
    }
    (
        tr_ui("Optional second hotkey with its own clip length").to_owned(),
        false,
    )
}

fn hotkeys_and_overlay(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64) -> bool {
    let mut changed = hotkeys(ui, state);
    changed |= overlay(ui, state, now_secs);
    changed
}

fn hotkeys(ui: &mut Ui, state: &mut RewindUiState) -> bool {
    let mut changed = false;
    let (ptt_hint, _) = push_to_talk_hint(&state.snapshot.config);
    let (sec_hint, _) = secondary_save_clip_hint(&state.snapshot.config);
    let mut target = None;
    section_card(ui, Icon::Hotkeys, "Hotkeys", None, |ui| {
        if row(ui, "Open / Close Rewind", "Hold the controller buttons briefly", |ui| {
            hotkey_button(ui, "Open / Close Rewind", &state.snapshot.config.hotkey_toggle_app)
        }) {target=Some(RebindTarget::ToggleApp);}
        if row(
            ui,
            "Save Clip",
            "Save the last minute of gameplay right away",
            |ui| hotkey_button(ui, "Save Clip", &state.snapshot.config.hotkey_save_clip),
        ) {
            target = Some(RebindTarget::SaveClip);
        }
        row(ui, "Second Save Clip", &sec_hint, |ui| {
            if hotkey_button(
                ui,
                "Second Save Clip",
                &state.snapshot.config.hotkey_save_clip_secondary,
            ) {
                target = Some(RebindTarget::SaveClipSecondary);
            }
            let cur = state.snapshot.config.replay_length_secondary_secs;
            let cur_lbl = secondary_clip_length_label(cur);
            let list = || {
                SECONDARY_CLIP_LENGTHS
                    .iter()
                    .map(|&(_, l)| Opt::from(tr_ui(l)))
                    .collect()
            };
            if let Some(i) = select(
                ui,
                "secondary_clip_length",
                &cur_lbl,
                None,
                list,
                |i| SECONDARY_CLIP_LENGTHS[i].0 == cur,
            ) {
                state.snapshot.config.replay_length_secondary_secs = SECONDARY_CLIP_LENGTHS[i].0;
                changed = true;
            }
        });
        let rows = [
            (
                "Toggle Recording",
                "Start or stop continuous manual game/screen recording",
                state.snapshot.config.hotkey_toggle_recording.as_str(),
                RebindTarget::ToggleRecording,
            ),
            (
                "Toggle Instant Replay",
                "Turn instant replay buffer on or off",
                state.snapshot.config.hotkey_toggle_replay.as_str(),
                RebindTarget::ToggleReplay,
            ),
            (
                "Toggle Microphone",
                "Mute or unmute microphone recording globally",
                state.snapshot.config.hotkey_toggle_mic.as_str(),
                RebindTarget::ToggleMic,
            ),
            (
                "Push to Talk",
                ptt_hint.as_str(),
                state.snapshot.config.hotkey_push_to_talk.as_str(),
                RebindTarget::PushToTalk,
            ),
            (
                "Snipping Tool",
                "Launch lossless on-demand screenshot overlay",
                state.snapshot.config.snip_hotkey.as_str(),
                RebindTarget::Snip,
            ),
        ];
        for (title, hint, combo, rebind) in rows {
            if row(ui, title, hint, |ui| hotkey_button(ui, title, combo)) {
                target = Some(rebind);
            }
        }
    });
    if let Some(target) = target {
        state.rebind_target = target;
    }
    changed
}

fn snipping(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64) -> bool {
    let mut changed = false;
    let mut launch = false;
    let mut rebind = false;
    let cfg = &mut state.snapshot.config;
    let mut enabled = cfg.snip_enabled;
    let snip_status = if !enabled {
        tr_ui("Off").to_owned()
    } else if let Some(k)=crate::ui::pad::hint(ui,"Snipping Tool") {
        k.label()
    } else if cfg.snip_replace_win_shift_s {
        "Win + Shift + S".to_owned()
    } else {
        let keys = key_labels(&cfg.snip_hotkey);
        if keys.is_empty() { tr_ui("On").to_owned() } else { keys.join(" + ") }
    };
    let snip_fold = if state.store_build { &SNIP_FOLD_STORE } else { &SNIP_FOLD };
    let switched = folding(ui, Icon::Snipping, snip_fold, Some(snip_status), Some(&mut enabled), |ui| card(ui, |ui| {
        let on = cfg.snip_enabled;
        let (title, hint) = TAKE_SNIP;
        row_if(ui, on, title, hint, |ui| {
            launch = button(ui, Look::OnCard, NO_ICON, tr_ui(title)).clicked();
        });
        let title = "Snipping Hotkey";
        row_if(ui, on, title, "Custom shortcut to open the snipping overlay", |ui| {
            rebind = hotkey_button(ui, title, &cfg.snip_hotkey);
        });
        if !state.store_build {
            let title = "Replace Windows Snip (Win+Shift+S)";
            let hint = "Disables the built-in Windows shortcut (sign out or restart Explorer once to apply)";
            row_if(ui, on, title, hint, |ui| {
                changed |= toggle(ui, title, tr_ui(title), &mut cfg.snip_replace_win_shift_s);
            });
        }
        let title = "Auto-Copy Lossless Image";
        let hint = "Copy pixel-exact PNG + DIB to clipboard when snipping";
        row_if(ui, on, title, hint, |ui| {
            changed |= toggle(ui, title, tr_ui(title), &mut cfg.snip_auto_copy);
        });
        let title = "Auto-Save Lossless PNG";
        let folder = cfg.effective_snip_folder().display().to_string();
        row_if(ui, on, title, &format!("{} {folder}", tr_ui("Save PNG to")), |ui| {
            changed |= toggle(ui, title, tr_ui(title), &mut cfg.snip_auto_save);
            if button(ui, Look::OnCard, NO_ICON, tr_ui("Browse")).clicked() {
                if let Some(dir) = rewind::win_ffi::pick_folder_dialog(&folder) {
                    cfg.snip_folder = dir;
                    changed = true;
                }
            }
        });
    }));
    cfg.snip_enabled = enabled;
    changed |= switched;
    if rebind {
        state.rebind_target = RebindTarget::Snip;
    }
    if launch {
        state.dispatch_ipc(IpcRequest::LaunchSnip, now_secs);
    }
    changed
}

fn storage(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64) -> bool {
    let mut changed = false;
    section_card(ui, Icon::Storage, "Storage", Some(SettingsCategory::Storage), |ui| {
        let folder = state.snapshot.config.clips_folder.clone();
        row(ui, "Clips Folder", &folder, |ui| {
            if button(ui, Look::OnCard, NO_ICON, tr_ui("Browse")).clicked() {
                state.dispatch_ipc(IpcRequest::PickFolder, now_secs);
            }
            let rescan = button(ui, Look::OnCard, NO_ICON, tr_ui("Rescan"));
            if rescan.clicked() {
                state.dispatch_ipc(IpcRequest::SyncLibrary, now_secs);
            }
            tip(rescan.resp, tr_ui("Look for clips added outside Rewind"), "");
        });
        let hint = "Detect Medal, ShadowPlay, OBS, SteelSeries, Outplayed, or Xbox Game Bar clips";
        row(ui, "Import from Another Clipper", hint, |ui| {
            if button(ui, Look::OnCard, NO_ICON, tr_ui("Scan & Import")).clicked() {
                start_import(state);
            }
        });
        let used = state.used_storage_gb();
        let cfg = &mut state.snapshot.config;
        let limit = cfg.max_storage_gb;
        let hint = if limit == 0 {
            format!("{used:.2} GB {}", tr_ui("used"))
        } else {
            format!(
                "{used:.2} GB {} {limit} GB. {}",
                tr_ui("used of"),
                tr_ui("Drag to the end for no limit")
            )
        };
        let title = "Maximum Storage Limit";
        row(ui, title, &hint, |ui| {
            let mut v = if limit == 0 { 510.0 } else { limit.clamp(50, 500) as f32 };
            if slider_row(ui, title, &mut v, 50.0..=510.0, 10.0, |v| {
                if v >= 510.0 {
                    tr_ui("No limit").to_owned()
                } else {
                    format!("{v:.0} GB")
                }
            }) {
                cfg.max_storage_gb = if v >= 510.0 { 0 } else { v as u32 };
                changed = true;
            }
        });
        changed |= switch_row(
            ui,
            "Auto-Delete Oldest Clips",
            "Automatically free space when reaching quota (Favorites are protected)",
            &mut cfg.auto_delete_oldest,
        );
    });
    changed
}

pub const KEYSTROKES: (&str, &str) = (
    "What Your Clips Show",
    "Experimental. Shows Q W E R T, A S D F G, Z X C V B, ~, 1 to 5, Shift, Ctrl, Alt, Space, Tab and the mouse buttons in new clips. That is enough to read parts of what you type in a game chat, so check a clip before you share it.",
);

pub const KEYSTROKE_PREVIEW: (&str, &str) = (
    "Keystroke Preview",
    "This is how the keys look in your clips. Pressed keys turn white.",
);

pub const KEYSTROKE_MOUSE: (&str, &str) = (
    "Show Mouse Buttons",
    "Draws a mouse next to the keys. Off shows only the keyboard.",
);

pub const KEYSTROKE_DESKTOP: (&str, &str) = (
    "Also on Desktop",
    "Shows the keys while you record the Desktop too. Clips can then show parts of passwords and messages you type.",
);

pub fn keystroke_preview_size(room: f32) -> Vec2 {
    let w = if room < 700.0 { room.min(400.0) } else { 480.0 };
    Vec2::new(w, w * 9.0 / 16.0).floor()
}

pub const KEYSTROKE_WAIT: &str = "Not showing right now";

pub fn keystroke_wait(now: &DaemonSnapshot) -> Option<&'static str> {
    let cfg = &now.config.keystrokes;
    if !cfg.enabled {
        None
    } else if !now.replay_on && !now.recording_active {
        Some("Paused, the recorder is off")
    } else if now.manual_source.as_deref() == Some("Desktop") {
        (!cfg.desktop).then_some("You are recording the Desktop. Keys show when Rewind records a game, or turn on Also on Desktop.")
    } else if now.active_game.is_none() {
        Some("Waiting for a game")
    } else {
        None
    }
}

pub type KeystrokeSlider<'a> = (&'static str, &'static str, &'a mut u32, (f32, f32), &'static str);

pub fn keystroke_sliders(cfg: &mut KeystrokeConfig) -> [KeystrokeSlider<'_>; 3] {
    [
        ("Keystroke Size", "How big the keys are in the video", &mut cfg.scale, (50.0, 200.0), "%"),
        ("Keystroke Distance", "How far the keys are from the edge of the video", &mut cfg.margin, (0.0, 200.0), " px"),
        ("Keystroke Opacity", "How see-through the keys are", &mut cfg.opacity, (20.0, 100.0), "%"),
    ]
}

const CORNERS: [(OverlayPosition, &str); 4] = [
    (OverlayPosition::TopLeft, "Top Left"),
    (OverlayPosition::TopRight, "Top Right"),
    (OverlayPosition::BottomLeft, "Bottom Left"),
    (OverlayPosition::BottomRight, "Bottom Right"),
];

fn corner_select(ui: &mut Ui, id: &str, position: &mut OverlayPosition) -> bool {
    let at = CORNERS.iter().position(|c| c.0 == *position).unwrap_or(1);
    let list = || CORNERS.iter().map(|c| Opt::from(tr_ui(c.1))).collect();
    let picked = select(ui, id, tr_ui(CORNERS[at].1), None, list, |i| i == at);
    if let Some(i) = picked {
        *position = CORNERS[i].0;
    }
    picked.is_some()
}

fn keystrokes(ui: &mut Ui, state: &mut RewindUiState) -> bool {
    let wait = keystroke_wait(&state.snapshot);
    let before = state.snapshot.config.keystrokes;
    let status = wait
        .map(|why| format!("{}: {}", tr_ui(KEYSTROKE_WAIT), tr_ui(why)))
        .or_else(|| Some(tr_ui(if before.enabled { "On" } else { "Off" }).to_owned()));
    let mut enabled = before.enabled;
    folding(ui, Icon::Hotkeys, &KEYSTROKE_FOLD, status, Some(&mut enabled), |ui| card(ui, |ui| {
        let size = keystroke_preview_size(ui.available_width());
        let scene = state.color_preview(ui.ctx());
        let keys = state.keystroke_preview(ui.ctx(), size);
        let cfg = &mut state.snapshot.config.keystrokes;
        row(ui, KEYSTROKES.0, KEYSTROKES.1, |_| {});
        if let Some(why) = wait {
            row(ui, KEYSTROKE_WAIT, why, |_| {});
        }
        let on = cfg.enabled;
        let input_labels: Vec<&str> = rewind::config::KeystrokeInputMode::ALL
            .iter()
            .map(|m| tr_ui(m.label()))
            .collect();
        let cur_in = rewind::config::KeystrokeInputMode::ALL
            .iter()
            .position(|&m| m == cfg.input_mode)
            .unwrap_or(2);
        row_if(
            ui,
            on,
            "Keystroke Input",
            "Choose whether clips show keyboard, controller, or switch automatically",
            |ui| {
                if let Some(i) = options(ui, "keystroke_input_mode", &input_labels, cur_in) {
                    cfg.input_mode = rewind::config::KeystrokeInputMode::ALL[i];
                }
            },
        );
        let sym_labels: Vec<&str> = rewind::config::ControllerLabelStyle::ALL
            .iter()
            .map(|s| tr_ui(s.label()))
            .collect();
        let cur_sym = rewind::config::ControllerLabelStyle::ALL
            .iter()
            .position(|&s| s == cfg.controller_labels)
            .unwrap_or(0);
        row_if(
            ui,
            on && cfg.input_mode != rewind::config::KeystrokeInputMode::KeyboardMouse,
            "Controller Symbols",
            "Button icons shown on the controller overlay",
            |ui| {
                if let Some(i) = options(ui, "controller_symbols", &sym_labels, cur_sym) {
                    cfg.controller_labels = rewind::config::ControllerLabelStyle::ALL[i];
                }
            },
        );
        row_if(ui, on, KEYSTROKE_PREVIEW.0, KEYSTROKE_PREVIEW.1, |ui| {
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let round = Rounding::same(10.0);
            ui.painter().rect_filled(rect, round, surface_2());
            for texture in [&scene, &keys].into_iter().flatten() {
                egui::Image::new(texture).rounding(round).paint_at(ui, rect);
            }
        });
        let hint = "Choose which corner of the video shows the keys";
        row_if(ui, on, "Keystroke Corner", hint, |ui| {
            corner_select(ui, "keystroke_corner", &mut cfg.position);
        });
        for (title, hint, value, (low, high), unit) in keystroke_sliders(cfg) {
            row_if(ui, on, title, hint, |ui| {
                let mut v = *value as f32;
                if slider_row(ui, title, &mut v, low..=high, 1.0, |v| format!("{v:.0}{unit}")) {
                    *value = v.round() as u32;
                }
            });
        }
        let (title, hint) = KEYSTROKE_MOUSE;
        row_if(ui, on, title, hint, |ui| toggle(ui, title, tr_ui(title), &mut cfg.mouse));
        let (title, hint) = KEYSTROKE_DESKTOP;
        row_if(ui, on, title, hint, |ui| toggle(ui, title, tr_ui(title), &mut cfg.desktop));
    }));
    state.snapshot.config.keystrokes.enabled = enabled;
    state.snapshot.config.keystrokes != before
}

fn overlay(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64) -> bool {
    const MODES: [(OverlayMode, &str); 3] = [
        (OverlayMode::CustomOverlay, "Overlay"),
        (OverlayMode::NativeToast, "Windows Notifications"),
        (OverlayMode::Disabled, "Off"),
    ];
    let mut changed = false;
    let mut test = false;
    let cfg = &mut state.snapshot.config.overlay;
    let own = cfg.mode == OverlayMode::CustomOverlay;
    section_card(ui, Icon::Bell, "Popup Notifications", Some(SettingsCategory::Overlay), |ui| {
        row(ui, "Overlay Mode", "Choose how Rewind confirms saved clips and actions", |ui| {
            let at = MODES.iter().position(|m| m.0 == cfg.mode).unwrap_or(0);
            let list = || MODES.iter().map(|m| Opt::from(tr_ui(m.1))).collect();
            if let Some(i) = select(ui, "overlay", tr_ui(MODES[at].1), None, list, |i| i == at) {
                cfg.mode = MODES[i].0;
                changed = true;
            }
        });
        let hint = "Choose which corner of your screen shows the popup";
        row_if(ui, own, "Screen Corner", hint, |ui| {
            changed |= corner_select(ui, "corner", &mut cfg.position);
        });
        let shown = cfg.mode != OverlayMode::Disabled;
        let hint = "Send a test popup right now to check its position and style";
        row_if(ui, shown, "Preview Notification", hint, |ui| {
            test = button(ui, Look::OnCard, NO_ICON, tr_ui("Test Overlay")).clicked();
        });
        let pct = ((cfg.opacity as f32 / 2.55).round()).clamp(40.0, 100.0);
        let summary = format!("{:.1}s · {pct:.0}%", cfg.duration_ms as f32 / 1000.0);
        inset_fold(ui, Icon::Settings, &POPUP_FOLD, Some(summary), |ui| {
            let title = "Display Duration";
            row_if(ui, own, title, "How long the popup stays on screen", |ui| {
                let mut v = cfg.duration_ms as f32;
                if slider_row(ui, title, &mut v, 500.0..=10_000.0, 250.0, |v| {
                    format!("{:.1}s", v / 1000.0)
                }) {
                    cfg.duration_ms = v as u32;
                    changed = true;
                }
            });
            let title = "Opacity";
            row_if(ui, own, title, "How see-through the popup is", |ui| {
                let mut v = (cfg.opacity as f32 / 2.55).round();
                if slider_row(ui, title, &mut v, 40.0..=100.0, 1.0, |v| format!("{v:.0}%")) {
                    cfg.opacity = (v * 2.55).round().clamp(100.0, 255.0) as u8;
                    changed = true;
                }
            });
            let title = "Smooth Animation";
            row_if(ui, own, title, "Smoothly animate the popup in and out", |ui| {
                changed |= toggle(ui, title, tr_ui(title), &mut cfg.animate_fade);
            });
            let title = "Hide from Recordings";
            let hint = "Keep the popup invisible in your recorded clips and streams";
            row_if(ui, own, title, hint, |ui| {
                changed |= toggle(ui, title, tr_ui(title), &mut cfg.exclude_from_capture);
            });
        });
    });
    changed |= keystrokes(ui, state);
    if test {
        state.dispatch_ipc(IpcRequest::TestOverlayToast, now_secs);
    }
    changed
}

fn use_palette_from_background(ctx: &egui::Context, state: &mut RewindUiState) {
    state.bg_cache_key = None;
    if let Some(rgb) = state.ensure_background_loaded(ctx) {
        if state.snapshot.config.auto_adjust_palette {
            state.snapshot.config.set_theme_accent_rgb(Some(rgb));
        }
    }
}

fn appearance(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64) -> bool {
    let mut changed = false;
    section_card(ui, Icon::Personalization, "Theme", None, |ui| {
        let hint = "Switch themes instantly. Your settings and clips stay the same";
        row(ui, "Interface Theme", hint, |ui| {
            let labels = UiTheme::ALL.map(|t| t.label());
            let at = index_of(&UiTheme::ALL, state.snapshot.config.ui_theme);
            if let Some(i) = options(ui, "theme", &labels, at) {
                state.snapshot.config.ui_theme = UiTheme::ALL[i];
                state.push_config_update(now_secs);
            }
        });
        let hint = "Auto fits your screen. Ctrl + and Ctrl - work too";
        row(ui, "App Size", hint, |ui| {
            const SIZES: [u32; 4] = [0, 100, 125, 150];
            let labels = [tr_ui("Auto"), "100%", "125%", "150%"];
            let at = index_of(&SIZES, state.snapshot.config.app_size_pct);
            if let Some(i) = options(ui, "app_size", &labels, at) {
                state.snapshot.config.app_size_pct = SIZES[i];
                changed = true;
            }
        });
        let cfg = &state.snapshot.config;
        let by_hand = cfg.background_image_path.is_empty() || !cfg.auto_adjust_palette;
        let hint = "Colors the buttons, toggles, sliders and storage circle";
        row_if(ui, by_hand, "Accent Color", hint, |ui| {
            changed |= accent_picker(ui, &mut state.snapshot.config);
        });
    });
    section_card(ui, Icon::Edit, "Profile", None, |ui| {
        let cfg = &mut state.snapshot.config;
        row(ui, "Profile Picture", "The picture shown in Rewind", |ui| {
            if button(ui, Look::OnCard, NO_ICON, tr_ui("Change Picture")).clicked() {
                if let Some(chosen) = pick_image_file_dialog() {
                    cfg.profile_avatar_path = chosen;
                    changed = true;
                }
            }
            if !cfg.profile_avatar_path.trim().is_empty()
                && button(ui, Look::OnCard, NO_ICON, tr_ui("Reset")).clicked()
            {
                cfg.profile_avatar_path.clear();
                changed = true;
            }
        });
        row(ui, "Display Name", "How would you like to be called?", |ui| {
            let id = Id::new("v1_display_name");
            let hint = tr_ui("Your name");
            changed |= text_field(ui, id, 220.0, &mut cfg.profile_name, hint, false).changed();
        });
    });
    section_card(ui, Icon::Capture, "Background", None, |ui| {
        let path = state.snapshot.config.background_image_path.clone();
        let hint = if path.is_empty() {
            "Optional PNG/JPG/GIF or looping MP4/MOV"
        } else {
            &path
        };
        row(ui, "Background Image / Video", hint, |ui| {
            if button(ui, Look::OnCard, NO_ICON, tr_ui("Choose File...")).clicked() {
                if let Some(chosen) = pick_image_file_dialog() {
                    state.snapshot.config.background_image_path = chosen;
                    use_palette_from_background(ui.ctx(), state);
                    changed = true;
                }
            }
            if !path.is_empty() && button(ui, Look::OnCard, NO_ICON, tr_ui("Reset")).clicked() {
                let cfg = &mut state.snapshot.config;
                cfg.background_image_path.clear();
                cfg.auto_adjust_palette = false;
                cfg.set_theme_accent_rgb(None);
                state.bg_cache_key = None;
                state.bg_texture = None;
                state.bg_ambient_tint = None;
                changed = true;
            }
        });
        let has_image = !state.snapshot.config.background_image_path.is_empty();
        let title = "Background Blur";
        let hint = "Soften custom background image or video behind cards and navigation";
        row_if(ui, has_image, title, hint, |ui| {
            let mut v = state.snapshot.config.background_blur as f32;
            if slider_row(ui, title, &mut v, 0.0..=40.0, 1.0, |v| format!("{v:.0} px")) {
                state.snapshot.config.background_blur = v as u32;
                changed = true;
            }
        });
        let title = "Background Brightness";
        let hint = "Adjust wallpaper dimming for contrast behind translucent UI";
        row_if(ui, has_image, title, hint, |ui| {
            let mut v = state.snapshot.config.background_brightness as f32;
            if slider_row(ui, title, &mut v, 5.0..=100.0, 1.0, |v| format!("{v:.0}%")) {
                state.snapshot.config.background_brightness = v as u32;
                changed = true;
            }
        });
        let title = "Auto-Adjust Palette from Background";
        let hint = if has_image {
            "Colors the app to match your background picture"
        } else {
            "Choose a background picture above to enable auto palette"
        };
        row_if(ui, has_image, title, hint, |ui| {
            let mut on = has_image && state.snapshot.config.auto_adjust_palette;
            if toggle(ui, title, tr_ui(title), &mut on) {
                state.snapshot.config.auto_adjust_palette = on;
                if on {
                    use_palette_from_background(ui.ctx(), state);
                } else {
                    state.snapshot.config.set_theme_accent_rgb(None);
                }
                changed = true;
            }
        });
    });
    section_card(ui, Icon::Discord, "Integrations", Some(SettingsCategory::Discord), |ui| {
        changed |= switch_row(
            ui,
            "Show Activity on Discord",
            "Displays active game and Instant Replay status on your Discord profile",
            &mut state.snapshot.config.discord_rich_presence,
        );
        let hint = "Optional key for wide game covers; game icons and Discord status work automatically via Discord and Steam";
        row(ui, "SteamGridDB Game Icons (Optional)", hint, |ui| {
            if button(ui, Look::OnCard, NO_ICON, tr_ui("Refresh")).clicked() {
                state.refresh_all_game_assets();
                changed = true;
            }
            if button(ui, Look::OnCard, NO_ICON, tr_ui("Get Key")).clicked() {
                open_url(STEAMGRIDDB_API_KEY_URL);
            }
            let id = Id::new("v1_steamgriddb_key");
            let key = &mut state.snapshot.config.steamgriddb_api_key;
            if text_field(ui, id, 170.0, key, tr_ui("Paste API key..."), true).changed() {
                state.clear_game_icon_cache();
                changed = true;
            }
        });
    });
    changed |= cloud_storage_section(ui, state, now_secs);
    changed
}

const LOCAL_DEL_OPTS: [(Option<u32>, &str); 5] = [
    (None, "Off"),
    (Some(0), "Immediately"),
    (Some(1), "1 day"),
    (Some(7), "7 days"),
    (Some(30), "30 days"),
];

const CLOUD_DEL_OPTS: [(Option<u32>, &str); 4] = [
    (None, "Never"),
    (Some(7), "7 days"),
    (Some(30), "30 days"),
    (Some(90), "90 days"),
];

fn cloud_storage_section(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64) -> bool {
    let mut changed = false;
    let connected = state.snapshot.cloud_connected;
    let busy = state.cloud.busy;
    section_card(ui, Icon::Export, "Cloud Storage (Optional)", None, |ui| {
        changed |= switch_row(
            ui,
            "Cloud Storage (Optional)",
            "Off by default. Connect your own Google Drive, Dropbox, or S3/R2 for 1-click playable links.",
            &mut state.snapshot.config.cloud.enabled,
        );
        if !state.snapshot.config.cloud.enabled {
            return;
        }
        ui.label(
            RichText::new(tr_ui(
                "Every upload (including automatic uploads) creates a link anyone with the link can open. Deleting a clip in Rewind leaves its cloud copy.",
            ))
            .font(caption_font())
            .color(ink_muted()),
        );
        ui.add_space(4.0);
        let prov_labels: Vec<&str> = rewind::config::CloudProviderKind::ALL
            .iter()
            .map(|p| p.label())
            .collect();
        let cur_prov = rewind::config::CloudProviderKind::ALL
            .iter()
            .position(|&p| p == state.snapshot.config.cloud.provider)
            .unwrap_or(0);
        row(ui, "Cloud Provider", "Choose your own storage service", |ui| {
            if let Some(i) = options(ui, "cloud_provider", &prov_labels, cur_prov) {
                state.snapshot.config.cloud.provider = rewind::config::CloudProviderKind::ALL[i];
                changed = true;
            }
        });
        let provider = state.snapshot.config.cloud.provider;
        match provider {
            rewind::config::CloudProviderKind::GoogleDrive => {
                let show_custom = !state.snapshot.config.cloud.gdrive_client_id.trim().is_empty();
                let mut draw_gdrive_fields = |ui: &mut Ui| {
                    row(ui, "Google Client ID", "OAuth desktop client ID (drive.file scope)", |ui| {
                        if text_field(
                            ui,
                            Id::new("v1_cloud_gdrive_id"),
                            210.0,
                            &mut state.snapshot.config.cloud.gdrive_client_id,
                            tr_ui("Paste client ID..."),
                            false,
                        )
                        .changed()
                        {
                            changed = true;
                        }
                    });
                    let mut save_secret = false;
                    let has_gdrive_secret = !state.cloud.gdrive_secret_draft.trim().is_empty();
                    row(ui, "Google Client Secret", "Optional; stored encrypted via Windows DPAPI", |ui| {
                        ui.add_enabled_ui(has_gdrive_secret, |ui| {
                            if button(ui, Look::OnCard, NO_ICON, tr_ui("Save Secret")).clicked() {
                                save_secret = true;
                            }
                        });
                        text_field(
                            ui,
                            Id::new("v1_cloud_gdrive_secret"),
                            170.0,
                            &mut state.cloud.gdrive_secret_draft,
                            tr_ui("Optional secret..."),
                            true,
                        );
                    });
                    if save_secret {
                        state.cloud_send_gdrive_secret(now_secs);
                    }
                };
                if show_custom {
                    draw_gdrive_fields(ui);
                } else {
                    egui::CollapsingHeader::new(tr_ui("Custom app key (Advanced)"))
                        .id_salt("v1_cloud_gdrive_adv")
                        .show(ui, draw_gdrive_fields);
                }
            }
            rewind::config::CloudProviderKind::Dropbox => {
                let show_custom = !state.snapshot.config.cloud.dropbox_app_key.trim().is_empty();
                let mut draw_dropbox_fields = |ui: &mut Ui| {
                    row(ui, "Dropbox App Key", "Redirect URI: http://localhost:47813/", |ui| {
                        if text_field(
                            ui,
                            Id::new("v1_cloud_dropbox_key"),
                            210.0,
                            &mut state.snapshot.config.cloud.dropbox_app_key,
                            tr_ui("Paste app key..."),
                            false,
                        )
                        .changed()
                        {
                            changed = true;
                        }
                    });
                };
                if show_custom {
                    draw_dropbox_fields(ui);
                } else {
                    egui::CollapsingHeader::new(tr_ui("Custom app key (Advanced)"))
                        .id_salt("v1_cloud_dropbox_adv")
                        .show(ui, draw_dropbox_fields);
                }
            }
            rewind::config::CloudProviderKind::S3 => {
                row(ui, "S3 Endpoint", "HTTPS endpoint URL (e.g. R2 or S3)", |ui| {
                    if text_field(
                        ui,
                        Id::new("v1_cloud_s3_endpoint"),
                        210.0,
                        &mut state.snapshot.config.cloud.s3_endpoint,
                        "https://...",
                        false,
                    )
                    .changed()
                    {
                        changed = true;
                    }
                });
                row(ui, "Bucket & Region", "Bucket name and region (leave empty for auto)", |ui| {
                    if text_field(
                        ui,
                        Id::new("v1_cloud_s3_region"),
                        90.0,
                        &mut state.snapshot.config.cloud.s3_region,
                        "auto",
                        false,
                    )
                    .changed()
                    {
                        changed = true;
                    }
                    if text_field(
                        ui,
                        Id::new("v1_cloud_s3_bucket"),
                        130.0,
                        &mut state.snapshot.config.cloud.s3_bucket,
                        tr_ui("Bucket name"),
                        false,
                    )
                    .changed()
                    {
                        changed = true;
                    }
                });
                row(ui, "Public Base URL", "Public HTTPS URL for playable clip links", |ui| {
                    if text_field(
                        ui,
                        Id::new("v1_cloud_s3_public"),
                        210.0,
                        &mut state.snapshot.config.cloud.s3_public_url,
                        "https://...",
                        false,
                    )
                    .changed()
                    {
                        changed = true;
                    }
                });
                row(ui, "Access Key ID", "S3 / R2 access key ID", |ui| {
                    if text_field(
                        ui,
                        Id::new("v1_cloud_s3_key"),
                        210.0,
                        &mut state.snapshot.config.cloud.s3_access_key_id,
                        tr_ui("Access key ID"),
                        false,
                    )
                    .changed()
                    {
                        changed = true;
                    }
                });
                let mut save_secret = false;
                let has_s3_secret = !state.cloud.s3_secret_draft.trim().is_empty();
                row(ui, "Secret Access Key", "Stored encrypted locally via Windows DPAPI", |ui| {
                    ui.add_enabled_ui(has_s3_secret, |ui| {
                        if button(ui, Look::OnCard, NO_ICON, tr_ui("Save Secret")).clicked() {
                            save_secret = true;
                        }
                    });
                    text_field(
                        ui,
                        Id::new("v1_cloud_s3_secret"),
                        170.0,
                        &mut state.cloud.s3_secret_draft,
                        tr_ui("Secret key..."),
                        true,
                    );
                });
                if save_secret {
                    state.cloud_send_s3_secret(now_secs);
                }
            }
        }
        let mut do_connect = false;
        let mut do_disconnect = false;
        let status_txt = if connected {
            tr_ui("Connected")
        } else {
            tr_ui("Not connected")
        };
        row(ui, "Account Status", status_txt, |ui| {
            ui.add_enabled_ui(!busy, |ui| {
                if connected && button(ui, Look::OnCard, NO_ICON, tr_ui("Disconnect")).clicked() {
                    do_disconnect = true;
                }
                let lbl = if provider == rewind::config::CloudProviderKind::S3 {
                    tr_ui("Test & Connect")
                } else {
                    tr_ui("Connect")
                };
                if button(ui, Look::Primary, NO_ICON, lbl).clicked() {
                    do_connect = true;
                }
            });
        });
        if do_connect {
            state.cloud_start_connect(now_secs);
        }
        if do_disconnect {
            state.cloud_disconnect(now_secs);
        }
        changed |= switch_row(
            ui,
            "Auto-Upload New Clips",
            "Uploads new clips automatically while idle (pauses while gaming or recording)",
            &mut state.snapshot.config.cloud.auto_upload,
        );
        let cur_ld = state.snapshot.config.cloud.local_delete_after_days;
        let cur_ld_lbl = LOCAL_DEL_OPTS
            .iter()
            .find(|&&(v, _)| v == cur_ld)
            .map(|&(_, l)| tr_ui(l))
            .unwrap_or(tr_ui("Off"));
        row(
            ui,
            "Auto-Delete Local Copy",
            "Moves local file to Recycle Bin only after verified upload (skips Favorites)",
            |ui| {
                let list = || LOCAL_DEL_OPTS.iter().map(|&(_, l)| Opt::from(tr_ui(l))).collect();
                if let Some(i) = select(ui, "cloud_local_del", cur_ld_lbl, None, list, |i| {
                    LOCAL_DEL_OPTS[i].0 == cur_ld
                }) {
                    state.snapshot.config.cloud.local_delete_after_days = LOCAL_DEL_OPTS[i].0;
                    changed = true;
                }
            },
        );
        let cur_cd = state.snapshot.config.cloud.cloud_delete_after_days;
        let cur_cd_lbl = CLOUD_DEL_OPTS
            .iter()
            .find(|&&(v, _)| v == cur_cd)
            .map(|&(_, l)| tr_ui(l))
            .unwrap_or(tr_ui("Never"));
        row(
            ui,
            "Auto-Delete Cloud Copy",
            "Removes old cloud copies when local copy still exists (skips Favorites)",
            |ui| {
                let list = || CLOUD_DEL_OPTS.iter().map(|&(_, l)| Opt::from(tr_ui(l))).collect();
                if let Some(i) = select(ui, "cloud_remote_del", cur_cd_lbl, None, list, |i| {
                    CLOUD_DEL_OPTS[i].0 == cur_cd
                }) {
                    state.snapshot.config.cloud.cloud_delete_after_days = CLOUD_DEL_OPTS[i].0;
                    changed = true;
                }
            },
        );
        let err_owned = state.snapshot.cloud_last_error.clone();
        let status_pair = state
            .cloud
            .status
            .as_ref()
            .map(|(m, e)| (m.as_str(), *e))
            .or_else(|| err_owned.as_deref().map(|e| (e, true)));
        if let Some((text, is_err)) = status_pair {
            if !text.is_empty() {
                let col = if is_err {
                    Color32::from_rgb(248, 113, 113)
                } else {
                    ink_muted()
                };
                ui.label(RichText::new(tr_ui(text)).font(caption_font()).color(col));
            }
        }
    });
    changed
}

fn accent_picker(ui: &mut Ui, cfg: &mut AppConfig) -> bool {
    let mut changed = false;
    let id = Id::new("v1_custom_accent");
    let custom = cfg.custom_accent_rgb.is_some();
    let look = if custom { Look::Primary } else { Look::OnCard };
    let pick = button(ui, look, NO_ICON, tr_ui("Custom"));
    if pick.clicked() {
        set_popup(ui.ctx(), id, !popup_open(ui.ctx(), id));
    }
    popup(ui.ctx(), id, pick.resp.rect, 256.0, true, false, |ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(6.0);
        ui.spacing_mut().slider_width = 228.0;
        let mut color = cfg.effective_accent_color();
        let alpha = egui::color_picker::Alpha::Opaque;
        if egui::color_picker::color_picker_color32(ui, &mut color, alpha) {
            cfg.custom_accent_rgb = Some([color.r(), color.g(), color.b()]);
            changed = true;
        }
    });
    for swatch in AccentColor::ALL.into_iter().rev() {
        let selected = !custom && cfg.accent_color == swatch;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
        let name = format!("{swatch:?}");
        let hit = click(ui, rect, Id::new(("v1_accent", &name)), tr_ui(&name), true);
        let t = ui
            .ctx()
            .animate_bool_with_time(Id::new(("v1_accent_on", &name)), selected, HOVER_SECS);
        ui.painter()
            .circle_filled(rect.center(), 11.0, hit.fill_button(swatch.color()));
        if t > 0.0 {
            ui.painter()
                .circle_stroke(rect.center(), 15.0, Stroke::new(2.0_f32, ink().gamma_multiply(t)));
        }
        if hit.clicked() {
            cfg.accent_color = swatch;
            cfg.custom_accent_rgb = None;
            changed = true;
        }
        tip(hit.resp, tr_ui(&name), "");
    }
    changed
}

fn about(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64) {
    card(ui, |ui| {
        let (head, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 56.0), Sense::hover());
        let logo = Rect::from_min_size(head.min, Vec2::splat(56.0));
        shell::paint_logo(ui, state, logo, 14.0);
        let x = logo.right() + 18.0;
        let title = small_title(ui, "Rewind", head.right() - x);
        paint_galley(ui, x, head.center().y - 11.0, title);
        let version = format!("{} v{CURRENT_VERSION}", tr_ui("Version"));
        text_left(ui, x, head.center().y + 15.0, &version, label_font(), ink_muted());
    });
    section_card(ui, Icon::Info, "Support", None, |ui| {
        let hint = "Copies system, GPU, monitor, settings, and recent warnings with paths and private names removed";
        row(ui, "Problem Report", hint, |ui| {
            if button(ui, Look::OnCard, NO_ICON, tr_ui("Copy Problem Report")).clicked() {
                request_problem_report(ui.ctx(), state, now_secs);
            }
        });
    });
    for (icon, title, entries) in [
        (Icon::Star, "Project", &info::PROJECT[..]),
        (Icon::StarFilled, "Credits", &info::CREDITS[..]),
    ] {
        section_card(ui, icon, title, None, |ui| {
            for entry in entries {
                row(ui, entry.name, entry.text, |ui| {
                    if entry.url.is_empty() {
                        return;
                    }
                    let open = button(ui, Look::OnCard, NO_ICON, tr_ui(entry.action));
                    if open.clicked() {
                        open_url(entry.url);
                    }
                    tip(open.resp, entry.url, "");
                });
            }
        });
    }
}

fn update_card(ui: &mut Ui, state: &mut RewindUiState) {
    if state.store_build {
        return;
    }
    section_card(ui, Icon::Update, "Updates", Some(SettingsCategory::Updates), |ui| {
        let title = format!("Rewind v{CURRENT_VERSION}");
        let hint = match state.update_status {
            UpdateStatus::Idle => format!("{} v{CURRENT_VERSION}", tr_ui("Installed version:")),
            _ => panels::update_text(&state.update_status),
        };
        row(ui, &title, &hint, |ui| {
            if button(ui, Look::Primary, NO_ICON, tr_ui("Check Now")).clicked() {
                panels::check_now(state);
            }
            if button(ui, Look::OnCard, NO_ICON, tr_ui("Releases")).clicked() {
                open_url(RELEASES_PAGE_URL);
            }
        });
    });
}

fn share_settings(ui: &mut Ui, state: &mut RewindUiState, now_secs: f64) {
    state.poll_share_worker(ui.ctx(), now_secs);
    let busy = state.share.busy;
    state.share.flags.background = false;
    section_card(ui, Icon::Export, "Export", None, |ui| {
        switch_row(
            ui,
            "Theme & Colors",
            "Theme, accent color, blur, brightness, and auto-palette",
            &mut state.share.flags.theme_colors,
        );
        switch_row(
            ui,
            "Overlay & Keystrokes",
            "Popup style, position, and keystroke overlay settings",
            &mut state.share.flags.overlay_keystrokes,
        );
        switch_row(
            ui,
            "Video & Clipping",
            "Resolution, FPS, codec, quality, clip length, and stretch",
            &mut state.share.flags.video_clipping,
        );
        switch_row(
            ui,
            "Hotkeys",
            "Clip, recording, replay, mic, and snipping shortcuts",
            &mut state.share.flags.hotkeys,
        );
        let mut do_copy = false;
        row(
            ui,
            "Share Code",
            "Secrets, folders, and audio devices are never included",
            |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    if button(ui, Look::Primary, NO_ICON, tr_ui("Copy Code")).clicked() {
                        do_copy = true;
                    }
                });
            },
        );
        if do_copy {
            state.share_copy_code(ui.ctx());
        }
    });

    section_card(ui, Icon::Export, "Import", None, |ui| {
        let mut do_preview = false;
        row(
            ui,
            "Paste Share Code",
            "Paste an RWD1:... code to preview and apply",
            |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    if button(ui, Look::Primary, NO_ICON, tr_ui("Preview")).clicked() {
                        do_preview = true;
                    }
                    let id = Id::new("v1_share_code_input");
                    text_field(
                        ui,
                        id,
                        220.0,
                        &mut state.share.code_input,
                        tr_ui("Paste RWD1:... code"),
                        false,
                    );
                });
            },
        );
        if do_preview {
            state.share_preview_pasted_code();
        }

        if let Some(preview) = state.share.preview.clone() {
            ui.add_space(8.0);
            for line in &preview.lines {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{}:", tr_ui(line.label)))
                            .font(label_font())
                            .color(ink_muted()),
                    );
                    ui.label(
                        RichText::new(tr_ui(&line.value))
                            .font(label_font())
                            .color(ink()),
                    );
                });
            }
            ui.add_space(6.0);
            let mut do_apply = false;
            let mut do_cancel = false;
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    if button(ui, Look::Primary, NO_ICON, tr_ui("Apply")).clicked() {
                        do_apply = true;
                    }
                    if button(ui, Look::OnCard, NO_ICON, tr_ui("Cancel")).clicked() {
                        do_cancel = true;
                    }
                });
            });
            if do_apply {
                state.share_apply_pending(now_secs);
            }
            if do_cancel {
                state.share.pending_code = None;
                state.share.pending_bundle_path = None;
                state.share.preview = None;
            }
        }

        if state.share.undo_config.is_some() {
            ui.add_space(6.0);
            if button(ui, Look::OnCard, NO_ICON, tr_ui("Undo Last Import")).clicked() {
                state.share_undo(now_secs);
            }
        }
        if let Some((msg, is_err)) = &state.share.status {
            ui.add_space(6.0);
            let col = if *is_err {
                Color32::from_rgb(248, 113, 113)
            } else {
                ink_muted()
            };
            ui.label(RichText::new(tr_ui(msg)).font(caption_font()).color(col));
        }
    });
}

fn system(ui: &mut Ui, state: &mut RewindUiState) -> bool {
    let mut changed = false;
    section_card(ui, Icon::System, "Startup & language", None, |ui| {
        let cfg = &mut state.snapshot.config;
        row(ui, "Language", "Choose display language for Rewind", |ui| {
            let current = cfg.language;
            let list = || AppLanguage::ALL.map(|l| Opt::from(rtl::language_label(l))).into();
            if let Some(i) = select(ui, "language", current.label(), None, list, |i| {
                AppLanguage::ALL[i] == current
            }) {
                cfg.language = AppLanguage::ALL[i];
                changed = true;
            }
        });
        changed |= switch_row(
            ui,
            "Start with Windows",
            "Launch Rewind capture daemon automatically when Windows starts",
            &mut cfg.start_with_windows,
        );
        changed |= switch_row(
            ui,
            "Auto-Start Screen Capture on Launch",
            "Start desktop capture when Rewind starts (otherwise waits for a game or Desktop)",
            &mut cfg.auto_start_capture,
        );
        changed |= switch_row(
            ui,
            "Close UI on Game Launch",
            "Close the Rewind window when a game starts and reopen it after you exit the game",
            &mut cfg.close_ui_on_game_launch,
        );
        let hint = "Replay the first-run setup questions and interactive feature tour";
        row(ui, "Welcome & Quick Tour", hint, |ui| {
            if button(ui, Look::OnCard, NO_ICON, tr_ui("Replay Tour")).clicked() {
                state.force_onboarding_preview = true;
                state.onboarding_step = 0;
                state.tour_step = None;
                state.active_tab = NavTab::Home;
            }
        });
    });
    update_card(ui, state);
    changed
}

fn target_hotkey(cfg: &AppConfig, target: RebindTarget) -> (&'static str, &str) {
    match target {
        RebindTarget::ToggleApp => ("Open / Close Rewind", &cfg.hotkey_toggle_app),
        RebindTarget::SaveClip => ("Save Clip", &cfg.hotkey_save_clip),
        RebindTarget::SaveClipSecondary => ("Second Save Clip", &cfg.hotkey_save_clip_secondary),
        RebindTarget::ToggleMic => ("Toggle Microphone", &cfg.hotkey_toggle_mic),
        RebindTarget::PushToTalk => ("Push to Talk", &cfg.hotkey_push_to_talk),
        RebindTarget::ToggleRecording => ("Toggle Recording", &cfg.hotkey_toggle_recording),
        RebindTarget::ToggleReplay => ("Toggle Instant Replay", &cfg.hotkey_toggle_replay),
        RebindTarget::Snip => ("Snipping Tool", &cfg.snip_hotkey),
        RebindTarget::None => ("", ""),
    }
}

pub fn render_hotkey_screen(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    const SAVED_SECS: f64 = 0.9;
    let id = Id::new("v1_hotkey_screen");
    let waiting = state.rebind_target != RebindTarget::None;
    if waiting {
        ctx.data_mut(|d| d.insert_temp(id, (state.rebind_target, now_secs)));
    }
    let Some((target, last)) = ctx.data(|d| d.get_temp::<(RebindTarget, f64)>(id)) else {
        return;
    };
    let age = now_secs - last;
    if age > SAVED_SECS {
        ctx.data_mut(|d| d.remove::<(RebindTarget, f64)>(id));
        return;
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(16));
    let held = ctx.input(|i| i.modifiers);
    let held: Vec<&str> = [(held.ctrl, "Ctrl"), (held.alt, "Alt"), (held.shift, "Shift")]
        .into_iter()
        .filter_map(|(down, name)| down.then_some(name))
        .collect();
    let (name, combo) = target_hotkey(&state.snapshot.config, target);
    let shortcut = crate::ui::pad::shortcut(ctx, name, waiting);
    let (title, text) = if let Some(s) = shortcut {
        if !waiting {
            (s.label(), "Saved")
        } else {
            let prompt = if target == RebindTarget::PushToTalk {
                "Press one or more buttons"
            } else {
                "Press 2 or 3 buttons together"
            };
            (
                if state.controller_nav.binding.error.is_empty() {
                    tr_ui(prompt).to_owned()
                } else {
                    state.controller_nav.binding.error.clone()
                },
                "B cancels, Y for no hotkey",
            )
        }
    } else if !waiting {
        let keys = key_labels(combo);
        let shown = if keys.is_empty() {
            tr_ui("No hotkey").to_owned()
        } else {
            keys.join(" + ")
        };
        (shown, "Saved")
    } else if held.is_empty() {
        (
            tr_ui("Press a key").to_owned(),
            "Keyboard or Mouse 3/4/5 · Esc for no hotkey",
        )
    } else {
        (
            format!("{} +", held.join(" + ")),
            "Release to bind alone, or press another key",
        )
    };
    let screen = ctx.screen_rect();
    egui::Area::new(id)
        .order(Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            let fade = ctx.animate_bool_with_time(id.with("fade"), waiting || age < SAVED_SECS - 0.15, 0.15);
            ui.set_opacity(fade);
            ui.painter().rect_filled(rect, Rounding::ZERO, black(0.92));
            let c = rect.center();
            if let Some(s) = shortcut.filter(|s| s.combo.mask() != 0) {
                let center = c + Vec2::new(0.0, 100.0);
                let start = ctx.graphics_mut(|g| g.entry(ui.layer_id()).next_idx());
                s.paint(ui, center);
                ctx.graphics_mut(|g| {
                    let list = g.entry(ui.layer_id());
                    list.transform_range(
                        start,
                        list.next_idx(),
                        egui::emath::TSTransform::new(-center.to_vec2(), 2.0),
                    );
                });
            }
            let title = title_galley(
                ui,
                &title,
                if shortcut.is_some() { 34.0 } else { 62.0 },
                -0.04,
                Weight::Bold,
                rect.width() - 80.0,
            );
            paint_galley(ui, c.x - title.size().x * 0.5, c.y + 2.0, title);
            let lines = [
                (name, -54.5, font(18.0, Weight::Regular)),
                (text, 56.0, body_font()),
            ];
            for (line, dy, line_font) in lines {
                let w = text_w(ui, tr_ui(line), line_font.clone());
                text_left(ui, c.x - w * 0.5, c.y + dy, tr_ui(line), line_font, ink_muted());
            }
            if waiting && resp.clicked() {
                state.rebind_target = RebindTarget::None;
                ctx.data_mut(|d| d.remove::<(RebindTarget, f64)>(id));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_moves_to_the_first_matching_page() {
        let shown = |q| PAGES[shown_page(SettingsCategory::Capture, q, false)].title;
        assert_eq!(shown(""), "Video");
        assert_eq!(shown("codec"), "Video");
        assert_eq!(shown("keystroke"), "Hotkeys & Overlay");
        assert_eq!(shown("steamgrid"), "Appearance");
        assert_eq!(shown("zzz"), "Video");
    }

    #[test]
    fn push_to_talk_warns_about_a_mouse_hotkey_that_fires_with_it() {
        let shared = |ptt: &str, save: &str| {
            push_to_talk_shared_with(&AppConfig {
                mic_input_mode: MicInputMode::PushToTalk,
                hotkey_push_to_talk: ptt.to_owned(),
                hotkey_save_clip: save.to_owned(),
                ..AppConfig::default()
            })
        };
        assert_eq!(shared("Mouse 4", "Mouse 4"), Some("Save Clip"));
        assert_eq!(shared("Ctrl+Mouse 4", "Mouse 4"), Some("Save Clip"));
        assert_eq!(shared("Ctrl+Mouse 4", "Mouse 5"), None);
        assert_eq!(shared("Ctrl+Mouse 4", "Alt+Mouse 4"), None);
        assert_eq!(shared("Ctrl+V", "V"), None);
    }

    #[test]
    fn every_old_page_leads_to_one_new_page() {
        for category in SettingsCategory::ALL {
            let homes = PAGES.iter().filter(|p| p.categories.contains(&category));
            assert_eq!(homes.count(), 1, "{category:?}");
        }
    }

    const EVERY_SETTING: [&str; 90] = [
        "Color Preview",
        "Brightness",
        "Contrast",
        "Saturation",
        "Hue",
        "Resolution & Frame Rate",
        "Video Codec & Container",
        "Hardware Encoder & Rate Control",
        "CQP Quality Target",
        "CBR Bitrate Target",
        "Capture Sharpening (Experimental)",
        "Low-End / Eco Mode",
        "VSync / Refresh Rate",
        "Game Audio (System Loopback)",
        "Microphone Device",
        "Separate Audio Tracks",
        "Voice / Comms Track",
        "Music / Media Track",
        "Custom Audio Tracks",
        "Volume",
        "Record Start",
        "Record Stop",
        "Microphone Unmute",
        "Microphone Mute",
        "Audio Diagnostics Log",
        "Recognized Game Executables",
        "Ignored Executables & Apps",
        "Clip Length",
        "Post-Clip Tail (Instant)",
        "Allow Overlapping Clips",
        "Voice Clip Trigger (\"Rewind, clip that\")",
        "Auto-Start Screen Capture on Launch",
        "Auto-Switch to Game Capture",
        "Clip Editor",
        "Clip Aspect Ratio",
        "Enable Auto Clip",
        "Mark Kills Only (Don't Auto-Save)",
        "Loud Moment Detection (Any Game)",
        "Loud Moment Sensitivity",
        "Combine Nearby Moments",
        "Wait Between Clips",
        "Take Snip",
        "Snipping Hotkey",
        "Replace Windows Snip (Win+Shift+S)",
        "Auto-Copy Lossless Image",
        "Auto-Save Lossless PNG",
        "Clips Folder",
        "Import from Another Clipper",
        "Maximum Storage Limit",
        "Auto-Delete Oldest Clips",
        "Save Clip",
        "Toggle Recording",
        "Toggle Instant Replay",
        "Toggle Microphone",
        "Snipping Tool",
        "Overlay Mode",
        "Screen Corner",
        "Preview Notification",
        "Display Duration",
        "Opacity",
        "Smooth Animation",
        "Hide from Recordings",
        "What Your Clips Show",
        "Keystroke Input",
        "Controller Symbols",
        "Keystroke Preview",
        "Keystroke Corner",
        "Keystroke Size",
        "Keystroke Distance",
        "Keystroke Opacity",
        "Show Mouse Buttons",
        "Also on Desktop",
        "Interface Theme",
        "App Size",
        "Profile Picture",
        "Display Name",
        "Show Activity on Discord",
        "Background Image / Video",
        "Background Blur",
        "Background Brightness",
        "Auto-Adjust Palette from Background",
        "Accent Color",
        "SteamGridDB Game Icons (Optional)",
        "Language",
        "Start with Windows",
        "Close UI on Game Launch",
        "Welcome & Quick Tour",
        "Counter-Strike 2 & Dota 2",
        "League of Legends",
        "Problem Report",
    ];

    fn drawn_rows(theme: UiTheme, rate_control: RateControl) -> Vec<Vec<&'static str>> {
        let mut state = RewindUiState::for_tests();
        let cfg = &mut state.snapshot.config;
        cfg.ui_theme = theme;
        cfg.rate_control = rate_control;
        cfg.separate_audio_tracks = true;
        cfg.auto_clip.audio_spike_enabled = true;
        UI_THEME.with(|t| t.set(theme));
        let drawn = PAGES.iter().map(|page| {
            let ctx = egui::Context::default();
            crate::setup_fonts(&ctx);
            for fold in [
                &COLOR_FOLD,
                &SOUND_FOLD,
                &SNIP_FOLD,
                &KEYSTROKE_FOLD,
                &POPUP_FOLD,
                &GAMES_FOLD,
                &TIMING_FOLD,
            ] {
                motion::open_fold(&ctx, fold.id());
            }
            state.settings_category = page.categories[0];
            for n in 0..3 {
                let size = Vec2::new(1280.0, 4000.0);
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                    time: Some(n as f64),
                    ..Default::default()
                };
                let _ = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| render(ui, &mut state, n as f64));
                });
            }
            let shown = |title: &&str| {
                ctx.data(|d| d.get_temp::<Vec2>(Id::new(("v1_row", *title))).is_some())
            };
            EVERY_SETTING.into_iter().filter(shown).collect()
        });
        let drawn = drawn.collect();
        UI_THEME.with(|t| t.set(UiTheme::Rewind));
        drawn
    }

    #[test]
    fn no_setting_got_lost() {
        for theme in [UiTheme::Rewind, UiTheme::RewindRefresh] {
            let cqp = drawn_rows(theme, RateControl::Cqp);
            let cbr = drawn_rows(theme, RateControl::Cbr);
            for title in EVERY_SETTING {
                let on = |page: usize| {
                    let known = PAGES[page].rows.iter().chain(PAGES[page].advanced).any(|r| *r == title);
                    known && (cqp[page].contains(&title) || cbr[page].contains(&title))
                };
                let drawn: Vec<usize> = (0..PAGES.len()).filter(|p| on(*p)).collect();
                assert_eq!(drawn.len(), 1, "{title} is drawn on {drawn:?}");
            }
        }
    }

    #[test]
    fn a_link_or_a_search_scrolls_to_its_place() {
        let scrolled = |category: SettingsCategory, query: &str| {
            let ctx = egui::Context::default();
            crate::setup_fonts(&ctx);
            let mut state = RewindUiState::for_tests();
            state.settings_category = category;
            state.settings_search = query.to_owned();
            jump_to(&ctx, category);
            for n in 0..8 {
                let size = Vec2::new(1280.0, 600.0);
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                    time: Some(n as f64 * 0.1),
                    ..Default::default()
                };
                let _ = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| render(ui, &mut state, n as f64));
                });
            }
            let page = &PAGES[shown_page(category, query, false)];
            let scroll = Id::new(("smooth_bounce_scroll", page.title));
            ctx.data(|d| d.get_temp::<BounceScrollState>(scroll)).map_or(-1.0, |s| s.current_y)
        };
        assert_eq!(scrolled(SettingsCategory::Clipping, ""), 0.0);
        assert!(scrolled(SettingsCategory::Storage, "") > 150.0);
        assert!(scrolled(SettingsCategory::Snipping, "") > scrolled(SettingsCategory::Storage, ""));
        assert!(scrolled(SettingsCategory::Capture, "opacity") > 400.0);
    }

    #[test]
    fn an_app_is_only_in_one_list() {
        let mut games = vec!["cs2.exe".to_owned()];
        let mut ignored = vec!["Yapfast.exe".to_owned()];
        assert!(put_entry("yapfast.exe", &mut games, &mut ignored));
        assert!(ignored.is_empty());
        assert_eq!(games.len(), 2);
        assert!(!put_entry("CS2.exe", &mut games, &mut ignored));
        assert!(!put_entry("  ", &mut games, &mut ignored));
    }
}
