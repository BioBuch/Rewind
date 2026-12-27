use super::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Weight {
    Regular,
    Medium,
    SemiBold,
    Bold,
}

pub fn font(size: f32, weight: Weight) -> FontId {
    match weight {
        Weight::Regular | Weight::Medium => FontId::proportional(size),
        Weight::SemiBold => medal_semibold(size),
        Weight::Bold => FontId::new(size, egui::FontFamily::Name("segoe_bold".into())),
    }
}

thread_local! {
    static COMPACT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn compact<R>(add: impl FnOnce() -> R) -> R {
    let before = COMPACT.with(|c| c.replace(true));
    let result = add();
    COMPACT.with(|c| c.set(before));
    result
}

fn roomy(size: f32, compact: f32) -> f32 {
    if COMPACT.with(|c| c.get()) { compact } else { size }
}

pub fn body_font() -> FontId {
    pick(font(roomy(15.0, 14.0), Weight::Regular), font(13.5, Weight::Regular))
}

pub fn label_font() -> FontId {
    font(pick(roomy(14.0, 13.0), 12.5), Weight::Medium)
}

pub fn caption_font() -> FontId {
    font(pick(roomy(13.0, 12.0), 11.5), Weight::Medium)
}

pub fn micro_font() -> FontId {
    font(pick(12.0, 10.5), Weight::Medium)
}

pub fn text_w(ui: &Ui, text: &str, font: FontId) -> f32 {
    ui.painter().layout_no_wrap(text.to_owned(), font, ink()).size().x
}

pub fn over(base: Color32, layer: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let keep = 1.0 - layer.a() as f32 / 255.0 * t;
    let mix = |b: u8, l: u8| (l as f32 * t + b as f32 * keep).round().min(255.0) as u8;
    Color32::from_rgba_premultiplied(
        mix(base.r(), layer.r()),
        mix(base.g(), layer.g()),
        mix(base.b(), layer.b()),
        mix(base.a(), layer.a()),
    )
}

pub fn black(alpha: f32) -> Color32 {
    Color32::from_black_alpha((alpha * 255.0) as u8)
}

pub fn title_galley(
    ui: &Ui,
    text: &str,
    size: f32,
    tracking: f32,
    weight: Weight,
    max_w: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat {
            font_id: font(size, weight),
            extra_letter_spacing: size * tracking,
            color: ink(),
            ..Default::default()
        },
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w);
    ui.painter().layout_job(job)
}

pub fn small_title(ui: &Ui, text: &str, max_w: f32) -> std::sync::Arc<egui::Galley> {
    title_galley(ui, text, pick(22.0, 18.0), pick(-0.02, -0.01), Weight::SemiBold, max_w)
}

pub fn paint_galley(ui: &Ui, left: f32, cy: f32, galley: std::sync::Arc<egui::Galley>) -> Rect {
    let rect = Rect::from_min_size(Pos2::new(left, cy - galley.size().y * 0.5), galley.size());
    ui.painter().galley(rect.min, galley, ink());
    rect
}

pub fn page_title(ui: &mut Ui, text: &str) {
    let (mut size, tracking, weight) =
        pick((roomy(62.0, 28.0), roomy(-0.04, -0.02), Weight::Bold), (25.0, -0.015, Weight::SemiBold));
    let height = pick(roomy(62.0, 36.0), 34.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let mut galley = title_galley(ui, text, size, tracking, weight, f32::INFINITY);
    if galley.size().x > rect.width() {
        size *= rect.width() / galley.size().x;
        galley = title_galley(ui, text, size, tracking, weight, rect.width());
    }
    paint_galley(ui, rect.left(), rect.center().y, galley);
}

pub fn text_left(ui: &Ui, x: f32, cy: f32, text: &str, font: FontId, color: Color32) -> Rect {
    ui.painter()
        .text(Pos2::new(x, cy), egui::Align2::LEFT_CENTER, text, font, color)
}

pub fn text_fit(ui: &Ui, x: f32, cy: f32, text: &str, font: FontId, color: Color32, w: f32) -> Rect {
    let text = fit_text_width(ui.painter(), text, font.clone(), w);
    text_left(ui, x, cy, &text, font, color)
}

pub fn text_right(ui: &Ui, x: f32, cy: f32, text: &str, font: FontId, color: Color32) -> Rect {
    ui.painter()
        .text(Pos2::new(x, cy), egui::Align2::RIGHT_CENTER, text, font, color)
}

pub fn icon_at(ui: &Ui, center: Pos2, size: f32, icon: Icon, color: Color32) {
    icons::paint(
        ui.painter(),
        Rect::from_center_size(center, Vec2::splat(size)),
        icon,
        color,
    );
}

pub fn picture(ui: &Ui, texture: egui::TextureId, rect: Rect, radius: f32, uv: Rect, tint: Color32) {
    ui.painter().add(egui::epaint::RectShape {
        rect,
        rounding: Rounding::same(radius),
        fill: tint,
        stroke: Stroke::NONE,
        blur_width: 0.0,
        fill_texture_id: texture,
        uv,
    });
}

pub fn loaded(ui: &Ui, id: Id, ready: bool) -> Color32 {
    let t = ui
        .ctx()
        .animate_bool_with_time(id.with("loaded"), ready, HOVER_SECS);
    Color32::WHITE.gamma_multiply(t)
}

pub fn painted(
    ctx: &egui::Context,
    id: Id,
    size: [usize; 2],
    color: impl Fn(f32, f32) -> Color32,
) -> TextureHandle {
    if let Some(texture) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return texture;
    }
    let mut image = egui::ColorImage::new(size, Color32::TRANSPARENT);
    for (i, pixel) in image.pixels.iter_mut().enumerate() {
        let (x, y) = (i % size[0], i / size[0]);
        *pixel = color(
            (x as f32 + 0.5) / size[0] as f32,
            (y as f32 + 0.5) / size[1] as f32,
        );
    }
    let texture = ctx.load_texture("v1_painted", image, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
    texture
}

pub struct Hit {
    pub resp: Response,
    pub hover: f32,
    pub pressed: bool,
}

impl Hit {
    pub fn clicked(&self) -> bool {
        self.resp.clicked()
    }

    pub fn fill(&self, base: Color32) -> Color32 {
        if self.pressed {
            over(base, pressed(), 1.0)
        } else {
            over(base, HOVER, self.hover)
        }
    }

    pub fn fill_button(&self, base: Color32) -> Color32 {
        if self.pressed {
            over(base, PRESSED_ON_BUTTON, 1.0)
        } else {
            over(base, HOVER_ON_BUTTON, self.hover)
        }
    }

    pub fn muted_to_ink(&self) -> Color32 {
        lerp_color(ink_muted(), ink(), self.hover)
    }
}

pub fn focus_ring(ui: &Ui, rect: Rect) {
    let ring = rect.expand(3.0);
    ui.painter().rect_stroke(
        ring,
        Rounding::same((ring.height() * 0.5).min(14.0)),
        Stroke::new(2.0_f32, ink()),
    );
}

pub fn click(ui: &Ui, rect: Rect, id: Id, label: &str, enabled: bool) -> Hit {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let resp = ui.interact(rect, id, sense);
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled && ui.is_enabled(), label)
    });
    let hover = ui.ctx().animate_bool_with_time(
        id.with("hover"),
        enabled && resp.hovered(),
        HOVER_SECS,
    );
    if resp.has_focus() {
        focus_ring(ui, rect);
    }
    let pressed = enabled && resp.is_pointer_button_down_on();
    let resp = resp.on_hover_cursor(if enabled {
        CursorIcon::PointingHand
    } else {
        CursorIcon::NotAllowed
    });
    Hit {
        resp,
        hover: ease_out_cubic(hover),
        pressed,
    }
}

pub fn tip(resp: Response, title: &str, detail: &str) -> Response {
    resp.on_hover_ui(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.label(RichText::new(title).font(caption_font()).color(ink()));
        if !detail.is_empty() {
            ui.label(RichText::new(detail).font(caption_font()).color(ink_muted()));
        }
    })
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Primary,
    Secondary,
    OnCard,
    OnCardDanger,
    Danger,
    Plain,
}

pub fn control_h() -> f32 {
    pick(roomy(40.0, 32.0), 32.0)
}

#[derive(Clone, Copy, Default)]
pub struct Icons {
    pub left: Option<Icon>,
}

pub const NO_ICON: Icons = Icons {
    left: None,
};

pub fn left_icon(icon: Icon) -> Icons {
    Icons {
        left: Some(icon),
    }
}

fn button_content_w(ui: &Ui, icons: Icons, label: &str) -> f32 {
    let icon_w = |i: Option<Icon>| if i.is_some() { 21.0 } else { 0.0 };
    text_w(ui, label, label_font()) + icon_w(icons.left)
}

pub fn button_w(ui: &Ui, icons: Icons, label: &str) -> f32 {
    button_content_w(ui, icons, label) + pick(roomy(32.0, 28.0), 26.0)
}

fn paint_button_content(ui: &Ui, rect: Rect, icons: Icons, label: &str, color: Color32) {
    let w = button_content_w(ui, icons, label);
    let mut x = rect.center().x - w * 0.5;
    if let Some(icon) = icons.left {
        icon_at(ui, Pos2::new(x + 6.5, rect.center().y), 13.0, icon, color);
        x += 21.0;
    }
    text_fit(
        ui,
        x.max(rect.left() + 8.0),
        rect.center().y,
        label,
        label_font(),
        color,
        rect.width() - 16.0,
    );
}

pub fn button_at(
    ui: &Ui,
    rect: Rect,
    id: Id,
    look: Look,
    icons: Icons,
    label: &str,
    enabled: bool,
) -> Hit {
    let hit = click(ui, rect, id, label, enabled);
    let (fill, fg) = match look {
        Look::Primary => (hit.fill_button(accent().button), accent().on_button),
        Look::Secondary => (hit.fill(glass(surface_2())), ink()),
        Look::OnCard => (hit.fill(on_card(surface_3())), ink()),
        Look::OnCardDanger => (hit.fill(pick(on_card(surface_3()), DANGER_SOFT)), danger()),
        Look::Danger => (hit.fill(pick(on_card(surface_2()), DANGER_SOFT)), danger()),
        Look::Plain => (hit.fill(Color32::TRANSPARENT), ink()),
    };
    let dim = if enabled { 1.0 } else { 0.4 };
    ui.painter()
        .rect_filled(rect, Rounding::same(button_round(rect.height())), fill.gamma_multiply(dim));
    paint_button_content(ui, rect, icons, label, fg.gamma_multiply(dim));
    hit
}

pub fn button(ui: &mut Ui, look: Look, icons: Icons, label: &str) -> Hit {
    let size = Vec2::new(button_w(ui, icons, label), control_h());
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    button_at(ui, rect, resp.id.with(label), look, icons, label, true)
}

pub fn round_button(ui: &Ui, rect: Rect, id: Id, icon: Icon, label: &str) -> Hit {
    let hit = click(ui, rect, id, label, true);
    ui.painter()
        .circle_filled(rect.center(), rect.width() * 0.5, hit.fill(glass(surface_2())));
    icon_at(ui, rect.center(), 18.0, icon, ink());
    hit
}

pub fn text_link(ui: &Ui, right: f32, cy: f32, id: Id, label: &str) -> Hit {
    let w = text_w(ui, label, label_font());
    let rect = Rect::from_min_max(
        Pos2::new(right - w - 20.0, cy - 14.0),
        Pos2::new(right, cy + 14.0),
    );
    let hit = click(ui, rect, id, label, true);
    let shift = 18.0 * hit.hover;
    text_right(ui, right - shift, cy, label, label_font(), hit.muted_to_ink());
    icon_at(
        ui,
        Pos2::new(right - 6.5, cy),
        13.0,
        Icon::ChevronRight,
        ink().gamma_multiply(hit.hover),
    );
    hit
}

pub fn highlight(
    ui: &Ui,
    mark: egui::layers::ShapeIdx,
    id: Id,
    key: impl std::hash::Hash,
    rect: Rect,
    radius: f32,
) {
    let at = motion::glide(ui, id, key, rect);
    ui.painter()
        .set(mark, egui::epaint::RectShape::filled(at, Rounding::same(radius), selected_fill()));
}

pub fn selected_ink(ui: &Ui, id: Id, hit: &Hit, selected: bool) -> Color32 {
    let on = ui
        .ctx()
        .animate_bool_with_time(id.with("selected"), selected, HOVER_SECS);
    lerp_color(hit.muted_to_ink(), selected_text(), on)
}

pub fn pill(ui: &Ui, rect: Rect, id: Id, label: &str, selected: bool) -> Hit {
    let hit = click(ui, rect, id, label, true);
    ui.painter().rect_filled(
        rect,
        Rounding::same(button_round(rect.height())),
        hit.fill(Color32::TRANSPARENT),
    );
    let color = selected_ink(ui, id, &hit, selected);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        label_font(),
        color,
    );
    hit
}

pub fn toggle_at(ui: &Ui, rect: Rect, id: Id, label: &str, on: bool, enabled: bool) -> bool {
    let hit = click(ui, rect, id, label, enabled);
    hit.resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, on, label)
    });
    let t = ui.ctx().animate_bool_with_time(id.with("on"), on, HOVER_SECS);
    let a = accent();
    let dim = if enabled { 1.0 } else { 0.4 };
    let track = over(hit.fill(on_card(track())), hit.fill_button(a.main), t);
    let knob = lerp_color(pick(ink_muted(), ink()), a.on_button, t);
    let size = pick(Vec2::new(roomy(44.0, 40.0), roomy(26.0, 22.0)), Vec2::new(40.0, 22.0));
    let rect = Rect::from_center_size(rect.center(), size);
    let round = rect.height() * 0.5;
    ui.painter()
        .rect_filled(rect, Rounding::same(round), track.gamma_multiply(dim));
    ui.painter().circle_filled(
        Pos2::new(egui::lerp(rect.left() + round..=rect.right() - round, t), rect.center().y),
        round - 3.0,
        knob.gamma_multiply(dim),
    );
    hit.clicked()
}

pub fn toggle(ui: &mut Ui, id: &str, label: &str, on: &mut bool) -> bool {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(44.0, 26.0), Sense::hover());
    let clicked = toggle_at(ui, rect, Id::new(("v1_toggle", id)), label, *on, true);
    if clicked {
        *on = !*on;
    }
    clicked
}

pub struct Opt {
    pub label: String,
    pub detail: Option<String>,
    pub enabled: bool,
}

impl<S: Into<String>> From<S> for Opt {
    fn from(label: S) -> Self {
        Self {
            label: label.into(),
            detail: None,
            enabled: true,
        }
    }
}

pub fn select(
    ui: &mut Ui,
    id: &str,
    current: &str,
    width: Option<f32>,
    options: impl FnOnce() -> Vec<Opt>,
    selected: impl Fn(usize) -> bool,
) -> Option<usize> {
    let id = Id::new(("v1_select", id));
    let w = width.unwrap_or_else(|| (text_w(ui, current, label_font()) + 53.0).min(260.0));
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, control_h()), Sense::hover());
    let hit = click(ui, rect, id, current, true);
    let open = popup_open(ui.ctx(), id);
    let base = on_card(surface_3());
    let fill = if open { over(base, open_fill(), 1.0) } else { hit.fill(base) };
    ui.painter().rect_filled(rect, Rounding::same(pick(10.0, 9.0)), fill);
    text_fit(
        ui,
        rect.left() + 14.0,
        rect.center().y,
        current,
        label_font(),
        ink(),
        rect.width() - 53.0 + 1.0,
    );
    chevron(ui, Pos2::new(rect.right() - 20.5, rect.center().y), id);
    if hit.clicked() {
        set_popup(ui.ctx(), id, !open);
    }
    if !popup_open(ui.ctx(), id) {
        return None;
    }
    let options = options();
    let menu_w = options
        .iter()
        .map(|o| {
            let detail = o.detail.as_deref().unwrap_or("");
            text_w(ui, &o.label, body_font()).max(text_w(ui, detail, caption_font()))
        })
        .fold(0.0, f32::max)
        + 24.0
        + 30.0
        + 16.0;
    let picked = popup(ui.ctx(), id, rect, menu_w.clamp(180.0, 380.0), true, false, |ui| {
        let mut picked = None;
        for (i, opt) in options.iter().enumerate() {
            if menu_option(ui, id.with(i), opt, selected(i)) {
                picked = Some(i);
            }
        }
        if options.is_empty() {
            menu_note(ui, tr_ui("Nothing found"));
        }
        picked
    })
    .flatten();
    if picked.is_some() {
        set_popup(ui.ctx(), id, false);
    }
    picked
}

pub fn chevron(ui: &Ui, center: Pos2, menu: Id) {
    let open = popup_open(ui.ctx(), menu);
    let up = ui
        .ctx()
        .animate_bool_with_time(menu.with("chevron"), open, HOVER_SECS);
    let dy = 2.1 - 4.2 * ease_out_cubic(up);
    ui.painter().add(Shape::line(
        vec![
            center + Vec2::new(-3.4, -dy * 0.8),
            center + Vec2::new(0.0, dy * 0.8),
            center + Vec2::new(3.4, -dy * 0.8),
        ],
        Stroke::new(1.5_f32, ink_muted()),
    ));
}

pub fn arrow(ui: &Ui, center: Pos2, turn: f32, half: Vec2, color: Color32) {
    let turned = egui::emath::Rot2::from_angle(turn * std::f32::consts::PI);
    let points = [Vec2::new(-half.x, -half.y), Vec2::new(0.0, half.y), Vec2::new(half.x, -half.y)];
    let points = points.map(|p| center + turned * p).to_vec();
    ui.painter().add(Shape::line(points, Stroke::new(1.5_f32, color)));
}

pub fn options(ui: &mut Ui, id: &str, labels: &[&str], selected: usize) -> Option<usize> {
    let widths: Vec<f32> = labels
        .iter()
        .map(|l| text_w(ui, l, label_font()) + 28.0)
        .collect();
    let total = widths.iter().sum::<f32>() + 8.0 + 2.0 * (labels.len() - 1) as f32;
    let (height, part_h) = pick((44.0, 36.0), (34.0, 26.0));
    let (rect, _) = ui.allocate_exact_size(Vec2::new(total, height), Sense::hover());
    ui.painter().rect_filled(rect, Rounding::same(pick(22.0, 11.0)), canvas());
    let mark = ui.painter().add(Shape::Noop);
    let mut x = rect.left() + 4.0;
    let mut picked = None;
    for (i, (label, w)) in labels.iter().zip(widths).enumerate() {
        let r = Rect::from_min_size(Pos2::new(x, rect.top() + 4.0), Vec2::new(w, part_h));
        x += w + 2.0;
        if i == selected {
            highlight(ui, mark, Id::new(("v1_options", id)), i, r, pick(18.0, 8.0));
        }
        if pill(ui, r, Id::new(("v1_option", id, i)), label, i == selected).clicked() && i != selected {
            picked = Some(i);
        }
    }
    picked
}

pub fn press_pos(ui: &Ui, resp: &Response) -> Option<Pos2> {
    let quick = resp.clicked() && ui.input(|i| i.pointer.primary_pressed());
    if resp.is_pointer_button_down_on() || quick {
        resp.interact_pointer_pos()
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
pub fn slider_at(
    ui: &Ui,
    rect: Rect,
    id: Id,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    muted: bool,
) -> bool {
    let knob_r = if rect.width() < 120.0 { 6.0 } else { pick(9.0, 7.5) };
    let (min, max) = (*range.start(), *range.end());
    let resp = ui
        .interact(rect.expand2(Vec2::new(0.0, 8.0)), id, Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::PointingHand);
    let old = *value;
    resp.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), old as f64, label));
    let left = rect.left() + knob_r;
    let span = rect.width() - knob_r * 2.0;
    let snap = |v: f32| (min + ((v - min) / step).round() * step).clamp(min, max);
    if let Some(p) = press_pos(ui, &resp) {
        *value = snap(min + (p.x - left) / span * (max - min));
    }
    if resp.has_focus() {
        focus_ring(ui, rect);
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            )
        });
        let steps = ui.input(|i| {
            i.num_presses(Key::ArrowRight) as f32 - i.num_presses(Key::ArrowLeft) as f32
        });
        if steps != 0.0 {
            *value = snap(*value + steps * step);
        }
    }
    let t = ((*value - min) / (max - min)).clamp(0.0, 1.0);
    let knob = Pos2::new(left + span * t, rect.center().y);
    let line = Rect::from_center_size(rect.center(), Vec2::new(rect.width(), pick(4.0, 5.0)));
    let p = ui.painter();
    p.rect_filled(line, Rounding::same(line.height() * 0.5), on_card(track()));
    if !muted {
        let fill = Rect::from_min_max(line.min, Pos2::new(knob.x, line.bottom()));
        p.rect_filled(fill, Rounding::same(line.height() * 0.5), accent().main);
    }
    let hover = ui
        .ctx()
        .animate_bool_with_time(id.with("hover"), resp.hovered(), HOVER_SECS);
    let drag = ui
        .ctx()
        .animate_bool_with_time(id.with("drag"), resp.dragged(), HOVER_SECS);
    let (ring, alpha) = (5.0 + 2.0 * drag, egui::lerp(0.16 * hover..=0.28, drag));
    p.circle_filled(knob, knob_r + ring, ink().gamma_multiply(alpha));
    p.circle_filled(knob, knob_r, if muted { ink_muted() } else { ink() });
    *value != old
}

pub fn slider(
    ui: &mut Ui,
    id: &str,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
) -> bool {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(220.0, 18.0), Sense::hover());
    slider_at(ui, rect, Id::new(("v1_slider", id)), label, value, range, step, false)
}

pub fn volume(ui: &mut Ui, id: &str, label: &str, value: &mut u32) -> bool {
    let id = Id::new(("v1_volume", id));
    let (rect, _) = ui.allocate_exact_size(Vec2::new(226.0, 28.0), Sense::hover());
    let speaker = Rect::from_center_size(
        Pos2::new(rect.left() + 8.0, rect.center().y),
        Vec2::splat(24.0),
    );
    let muted = *value == 0;
    let mut changed = false;
    let hit = click(ui, speaker, id.with("mute"), tr_ui(if muted { "Unmute" } else { "Mute" }), true);
    icon_at(
        ui,
        speaker.center(),
        16.0,
        if muted { Icon::SoundOff } else { Icon::SoundOn },
        if muted { danger() } else { hit.muted_to_ink() },
    );
    if hit.clicked() {
        let kept = ui.data(|d| d.get_temp::<u32>(id)).unwrap_or(100);
        *value = if muted { kept } else { 0 };
        changed = true;
    }
    tip(hit.resp, tr_ui(if muted { "Unmute" } else { "Mute" }), "");
    let track = Rect::from_center_size(
        Pos2::new(rect.left() + 28.0 + 75.0, rect.center().y),
        Vec2::new(150.0, 18.0),
    );
    let mut v = *value as f32;
    if slider_at(ui, track, id.with("slider"), label, &mut v, 0.0..=100.0, 1.0, muted) {
        *value = v as u32;
        changed = true;
    }
    if *value > 0 {
        ui.data_mut(|d| d.insert_temp(id, *value));
    }
    text_right(ui, rect.right(), rect.center().y, &format!("{value}%"), label_font(), ink());
    changed
}

fn edit_text(ui: &mut Ui, rect: Rect, id: Id, text: &mut String, hint: &str, masked: bool) -> Response {
    let mut layouter = rtl::layouter(label_font(), Some(ink()));
    let mut edit = TextEdit::singleline(text)
        .id(id)
        .frame(false)
        .margin(Margin::ZERO)
        .password(masked)
        .vertical_align(Align::Center)
        .font(label_font())
        .text_color(ink())
        .hint_text(RichText::new(hint).font(label_font()).color(ink_muted()));
    if !masked {
        edit = edit.layouter(&mut layouter);
    }
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    rtl::field(&mut ui, |ui| ui.put(rect, edit))
}

pub fn text_field(ui: &mut Ui, id: Id, w: f32, text: &mut String, hint: &str, masked: bool) -> Response {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, pick(roomy(44.0, 34.0), 34.0)), Sense::hover());
    let focused = ui.memory(|m| m.has_focus(id));
    ui.painter().rect(
        rect,
        Rounding::same(10.0),
        canvas(),
        Stroke::new(1.0_f32, if focused { ink_muted() } else { hairline() }),
    );
    edit_text(ui, rect.shrink2(Vec2::new(14.0, pick(roomy(8.0, 6.0), 6.0))), id, text, hint, masked)
}

pub fn search_field(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    text: &mut String,
    hint: &str,
    radius: f32,
    fill: Color32,
) {
    let focused = ui.memory(|m| m.has_focus(id));
    let hovered = ui.rect_contains_pointer(rect);
    let t = ui
        .ctx()
        .animate_bool_with_time(id.with("hover"), hovered || focused, HOVER_SECS);
    ui.painter().rect(
        rect,
        Rounding::same(radius),
        over(fill, HOVER, t),
        Stroke::new(1.0_f32, if focused { ink_muted() } else { Color32::TRANSPARENT }),
    );
    let cy = rect.center().y;
    icon_at(ui, Pos2::new(rect.left() + 21.5, cy), 15.0, Icon::Search, lerp_color(ink_muted(), ink(), t));
    let edit = Rect::from_min_max(
        Pos2::new(rect.left() + 39.0, rect.top() + 6.0),
        Pos2::new(rect.right() - if text.is_empty() { 14.0 } else { 34.0 }, rect.bottom() - 6.0),
    );
    let hint = fit_text_width(ui.painter(), hint, label_font(), edit.width());
    edit_text(ui, edit, id, text, &hint, false);
    if !text.is_empty() {
        let clear = Rect::from_center_size(Pos2::new(rect.right() - 20.0, cy), Vec2::splat(24.0));
        let hit = click(ui, clear, id.with("clear"), tr_ui("Clear"), true);
        icon_at(ui, clear.center(), 13.0, Icon::Close, hit.muted_to_ink());
        if hit.clicked() {
            text.clear();
        }
    }
}

pub fn hold_button_at(ui: &Ui, rect: Rect, id: Id, icons: Icons, label: &str, base: Color32) -> bool {
    let hit = click(ui, rect, id, label, true);
    let (mut held, mut fired) = ui
        .data(|d| d.get_temp::<(f32, bool)>(id))
        .unwrap_or((0.0, false));
    let dt = ui.input(|i| i.stable_dt).clamp(0.001, 0.05);
    let holding = hit.pressed
        || (hit.resp.has_focus()
            && ui.input(|i| i.key_down(Key::Space) || i.key_down(Key::Enter)));
    let mut confirmed = false;
    if holding {
        held = (held + dt / HOLD_SECS).min(1.0);
        if held >= 1.0 && !fired {
            fired = true;
            confirmed = true;
        }
        ui.ctx().request_repaint();
    } else {
        fired = false;
        if held > 0.0 {
            held = (held - dt * 2.8).max(0.0);
            ui.ctx().request_repaint();
        }
    }
    ui.data_mut(|d| d.insert_temp(id, (held, fired)));
    let round = Rounding::same(button_round(rect.height()));
    let base = pick(base, DANGER_SOFT);
    ui.painter()
        .rect_filled(rect, round, over(base, danger().gamma_multiply(0.16), hit.hover));
    if held > 0.0 {
        let filled = Rect::from_min_max(
            rect.min,
            Pos2::new(rect.left() + rect.width() * held, rect.bottom()),
        );
        ui.painter()
            .with_clip_rect(filled.intersect(ui.clip_rect()))
            .rect_filled(rect, round, pick(danger(), DANGER_FILL));
    }
    paint_button_content(ui, rect, icons, label, if held > 0.55 { ink() } else { danger() });
    tip(hit.resp, tr_ui("Hold to confirm"), "");
    confirmed
}

pub fn check_box(ui: &Ui, center: Pos2, on: f32) {
    let rect = Rect::from_center_size(center, Vec2::splat(pick(20.0, 17.0)));
    let a = accent();
    ui.painter().rect(
        rect,
        Rounding::same(6.0),
        a.button.gamma_multiply(on),
        Stroke::new(1.5_f32, lerp_color(Color32::from_rgb(0x6A, 0x6A, 0x6A), a.button, on)),
    );
    icon_at(ui, center, pick(13.0, 11.0), Icon::Check, a.on_button.gamma_multiply(on));
}

pub fn key_labels(combo: &str) -> Vec<String> {
    let combo = combo.trim();
    if combo.is_empty() || combo.eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    combo
        .split('+')
        .map(|part| rewind::win_ffi::hotkey_display_label(part.trim()))
        .collect()
}

pub fn keycaps_w(ui: &Ui, keys: &[String], big: bool) -> f32 {
    let (pad, gap) = if big { (20.0, 6.0) } else { (16.0, 6.0) };
    keys.iter()
        .map(|k| (text_w(ui, &k.to_uppercase(), micro_font()) + pad).max(22.0))
        .sum::<f32>()
        + gap * keys.len().saturating_sub(1) as f32
}

pub fn keycaps(ui: &Ui, left: f32, cy: f32, keys: &[String], big: bool) {
    let (h, pad, gap) = if big { (26.0, 20.0, 6.0) } else { (22.0, 16.0, 6.0) };
    let mut x = left;
    for key in keys {
        let key = key.to_uppercase();
        let w = (text_w(ui, &key, micro_font()) + pad).max(22.0);
        let rect = Rect::from_min_size(Pos2::new(x, cy - h * 0.5), Vec2::new(w, h));
        ui.painter().rect_filled(rect, Rounding::same(6.0), on_card(surface_3()));
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            key,
            micro_font(),
            ink(),
        );
        x += w + gap;
    }
}

pub fn dashed_box(ui: &Ui, rect: Rect, radius: f32) {
    let mut path = Vec::with_capacity(33);
    for (corner, start) in [
        (rect.right_top() + Vec2::new(-radius, radius), -FRAC_PI_2),
        (rect.right_bottom() - Vec2::splat(radius), 0.0),
        (rect.left_bottom() + Vec2::new(radius, -radius), FRAC_PI_2),
        (rect.left_top() + Vec2::splat(radius), FRAC_PI_2 * 2.0),
    ] {
        for i in 0..=7 {
            path.push(corner + Vec2::angled(start + FRAC_PI_2 * i as f32 / 7.0) * radius);
        }
    }
    path.push(path[0]);
    ui.painter().extend(Shape::dashed_line(
        &path,
        Stroke::new(1.5_f32, surface_3()),
        6.0,
        5.0,
    ));
}

pub fn dialog(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    text: &str,
    yes: &str,
    no: &str,
) -> Option<bool> {
    let screen = ctx.screen_rect();
    let mut answer = None;
    let shown = egui::Area::new(Id::new(id))
        .order(Order::Foreground)
        .constrain(false)
        .fade_in(false)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.interact(screen, Id::new(id).with("backdrop"), Sense::click_and_drag());
            ui.painter().rect_filled(screen, Rounding::ZERO, black(0.7));
            let text = ui.painter().layout(text.to_owned(), body_font(), ink_muted(), 362.0);
            let size = Vec2::new(420.0, 152.0 + text.size().y);
            let card = Rect::from_center_size(screen.center(), size);
            ui.painter().rect(
                card,
                Rounding::same(pick(24.0, 20.0)),
                surface_1(),
                Stroke::new(1.0_f32, hairline()),
            );
            let title = small_title(ui, title, 362.0);
            paint_galley(ui, card.left() + 29.0, card.top() + 42.0, title);
            let buttons = card.top() + 87.0 + text.size().y;
            ui.painter()
                .galley(card.min + Vec2::new(29.0, 63.0), text, ink_muted());
            for (i, (look, label)) in [(Look::Danger, yes), (Look::Primary, no)].into_iter().enumerate() {
                let rect = Rect::from_min_size(
                    Pos2::new(card.left() + 29.0 + 185.0 * i as f32, buttons),
                    Vec2::new(177.0, pick(40.0, 36.0)),
                );
                if button_at(ui, rect, Id::new((id, i)), look, NO_ICON, label, true).clicked() {
                    answer = Some(i == 0);
                }
            }
        });
    motion::enter(ctx, shown.response.layer_id, Some(screen.center()));
    answer
}

pub fn popup_open(ctx: &egui::Context, id: Id) -> bool {
    ctx.data(|d| d.get_temp::<bool>(id.with("open"))).unwrap_or(false)
}

pub fn set_popup(ctx: &egui::Context, id: Id, open: bool) {
    ctx.data_mut(|d| d.insert_temp(id.with("open"), open));
}

fn popup_rects_id() -> Id {
    Id::new("v1_popup_rects")
}

pub fn clear_popup_rects(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        let rects = d.get_temp::<Vec<Rect>>(popup_rects_id()).unwrap_or_default();
        d.insert_temp(popup_rects_id().with("last"), !rects.is_empty());
        d.insert_temp(popup_rects_id(), Vec::<Rect>::new());
    });
}

pub fn popup_was_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(popup_rects_id().with("last")))
        .unwrap_or(false)
}

fn popup_rects(ctx: &egui::Context) -> Vec<Rect> {
    ctx.data(|d| d.get_temp::<Vec<Rect>>(popup_rects_id()))
        .unwrap_or_default()
}

pub fn popup_frame(panel: bool, alpha: f32) -> egui::Frame {
    egui::Frame::none()
        .fill(if panel { surface_1() } else { pick(surface_2(), surface_1()) })
        .stroke(Stroke::new(1.0_f32, hairline()))
        .rounding(Rounding::same(if panel { pick(20.0, 17.0) } else { pick(16.0, 15.0) }))
        .inner_margin(Margin::same(if panel { 20.0 } else { 8.0 }))
        .shadow(Shadow {
            offset: Vec2::new(0.0, 16.0),
            blur: 40.0,
            spread: 0.0,
            color: black(if panel { 0.55 } else { 0.6 } * alpha),
        })
}

pub fn popup<R>(
    ctx: &egui::Context,
    id: Id,
    anchor: Rect,
    width: f32,
    align_right: bool,
    panel: bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    if !popup_open(ctx, id) {
        return None;
    }
    let screen = ctx.screen_rect().shrink(8.0);
    let last_h = ctx
        .data(|d| d.get_temp::<f32>(id.with("height")))
        .unwrap_or(0.0);
    let x = if align_right { anchor.right() - width } else { anchor.left() }
        .min(screen.right() - width)
        .max(screen.left());
    let below = anchor.bottom() + 8.0;
    let above = anchor.top() - 8.0 - last_h;
    let y = if below + last_h <= screen.bottom() {
        below
    } else if above >= screen.top() {
        above
    } else {
        (screen.bottom() - last_h).max(screen.top())
    };
    let pad = if panel { 20.0 } else { 8.0 };
    let children_from = popup_rects(ctx).len();
    let shown = egui::Area::new(id.with("area"))
        .order(Order::Foreground)
        .fixed_pos(Pos2::new(x, y))
        .constrain(false)
        .fade_in(false)
        .show(ctx, |ui| {
            popup_frame(panel, 1.0)
                .show(ui, |ui| {
                    let tallest = (screen.height() - pad * 2.0).min(if panel { 900.0 } else { 440.0 });
                    ui.set_width(width - pad * 2.0);
                    ui.set_max_height(tallest);
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    egui::ScrollArea::vertical()
                        .id_salt(id)
                        .max_height(tallest)
                        .show(ui, |ui| {
                            ui.set_width(width - pad * 2.0);
                            add(ui)
                        })
                        .inner
                })
                .inner
        });
    let rect = shown.response.rect;
    let from = Pos2::new(
        if align_right { rect.right() } else { rect.left() },
        if y >= below { rect.top() } else { rect.bottom() },
    );
    motion::enter(ctx, shown.response.layer_id, Some(from));
    let children = popup_rects(ctx).split_off(children_from);
    ctx.data_mut(|d| {
        d.insert_temp(id.with("height"), rect.height());
        d.get_temp_mut_or_default::<Vec<Rect>>(popup_rects_id()).push(rect);
    });
    let outside = ctx.input(|i| {
        i.pointer.any_pressed()
            && i.pointer.interact_pos().is_some_and(|p| {
                !rect.contains(p) && !anchor.contains(p) && !children.iter().any(|c| c.contains(p))
            })
    });
    let esc = children.is_empty()
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
    if outside || esc {
        set_popup(ctx, id, false);
    }
    Some(shown.inner)
}

pub fn menu_row(ui: &mut Ui, id: Id, label: &str, enabled: bool, h: f32, selected: bool) -> (Rect, Hit) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
    let hit = click(ui, rect, id, label, enabled);
    let fill = if selected {
        pick(hit.fill(surface_3()), hit.fill_button(accent().button))
    } else {
        surface_3().gamma_multiply(hit.hover)
    };
    ui.painter().rect_filled(rect, Rounding::same(10.0), fill);
    (rect, hit)
}

pub fn menu_h() -> f32 {
    pick(39.0, 32.0)
}

pub fn menu_option(ui: &mut Ui, id: Id, opt: &Opt, selected: bool) -> bool {
    let h = if opt.detail.is_some() { pick(54.0, 46.0) } else { menu_h() };
    let (rect, hit) = menu_row(ui, id, &opt.label, opt.enabled, h, selected);
    let dim = if opt.enabled { 1.0 } else { 0.4 };
    let w = rect.width() - 24.0 - if selected { 26.0 } else { 0.0 };
    let x = rect.left() + 12.0;
    let cy = rect.center().y;
    let name_y = if opt.detail.is_some() { cy - 9.0 } else { cy };
    let on_fill = selected && refresh();
    let color = if on_fill {
        accent().on_button
    } else if selected || opt.detail.is_some() || refresh() {
        ink()
    } else {
        hit.muted_to_ink()
    };
    text_fit(ui, x, name_y, &opt.label, body_font(), color.gamma_multiply(dim), w);
    if let Some(detail) = &opt.detail {
        let color = if on_fill { accent().on_button } else { ink_muted() };
        text_fit(ui, x, cy + pick(11.0, 9.5), detail, caption_font(), color.gamma_multiply(dim), w);
    }
    if selected {
        icon_at(ui, Pos2::new(rect.right() - 19.0, cy), 14.0, Icon::Check, color);
    }
    hit.clicked()
}

pub fn menu_pick(ui: &mut Ui, id: Id, label: &str, selected: bool) -> bool {
    menu_option(ui, id, &Opt::from(label), selected)
}

pub fn menu_note(ui: &mut Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::hover());
    text_left(ui, rect.left() + 12.0, rect.center().y, text, caption_font(), ink_muted());
}

pub fn line(ui: &mut Ui, space: f32) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), space * 2.0 + 1.0),
        Sense::hover(),
    );
    ui.painter()
        .hline(rect.x_range(), rect.center().y, Stroke::new(1.0_f32, hairline()));
}

pub fn game_icon(ui: &mut Ui, state: &mut RewindUiState, rect: Rect, game: &str, radius: f32) {
    let special = if game.eq_ignore_ascii_case("Desktop") {
        Some((Color32::from_rgb(0x4A, 0x50, 0x5C), Icon::Capture))
    } else if game.eq_ignore_ascii_case("Imported") {
        Some((Color32::from_rgb(0xD9, 0x3F, 0x66), Icon::Folder))
    } else {
        None
    };
    let round = Rounding::same(radius);
    if let Some((color, icon)) = special {
        ui.painter().rect_filled(rect, round, color);
        icon_at(ui, rect.center(), rect.width() * 0.56, icon, ink());
        return;
    }
    let load_id = Id::new(("v1_game_icon", game, rect.width() as u32));
    if let Some(tex) = state.get_or_fetch_game_icon(ui.ctx(), game) {
        let uv = medal_cover_uv(tex.size_vec2(), rect.size());
        picture(ui, tex.id(), rect, radius, uv, loaded(ui, load_id, true));
        return;
    }
    loaded(ui, load_id, false);
    ui.painter().rect_filled(rect, round, surface_3());
    let initial = game
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_default();
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        initial,
        font(rect.width() * 0.5, Weight::SemiBold),
        ink(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quick_click_moves_a_slider() {
        let ctx = egui::Context::default();
        let at = Pos2::new(150.0, 20.0);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut value = 0.0;
        for events in [vec![], vec![egui::Event::PointerMoved(at), button(true), button(false)]] {
            let input = egui::RawInput { events, ..Default::default() };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let rect = Rect::from_min_size(Pos2::new(50.0, 10.0), Vec2::new(200.0, 20.0));
                    slider_at(ui, rect, Id::new("s"), "s", &mut value, 0.0..=100.0, 1.0, false);
                });
            });
        }
        assert_eq!(value, 50.0);
    }
}
