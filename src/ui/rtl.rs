use super::*;
use egui::emath::Rot2;
use egui::epaint::text::{Row, TextFormat};
use egui::epaint::{ClippedShape, Mesh, TextShape};
use egui::layers::ShapeIdx;
use egui::{Event, Galley, LayerId, Painter};
use rewind::arabic;
use std::cell::{Cell, RefCell};
use std::sync::Arc;

const PAINTED_TIPS: [&str; 1] = ["nav_arrow_tip"];

#[derive(Clone, Copy)]
struct Island {
    layer: LayerId,
    rect: Rect,
    mirror: f32,
}

#[derive(Clone, Copy)]
enum Map {
    Mirror,
    Island(f32),
}

impl Map {
    fn x(self, x: f32, screen: f32) -> f32 {
        match self {
            Map::Mirror => screen - x,
            Map::Island(mirror) => x - screen + mirror,
        }
    }
}

thread_local! {
    static INSIDE: Cell<bool> = const { Cell::new(false) };
    static ISLANDS: RefCell<Vec<Island>> = const { RefCell::new(Vec::new()) };
    static FOUND: RefCell<Vec<Island>> = const { RefCell::new(Vec::new()) };
    static HELD: Cell<Option<(egui::PointerButton, Map)>> = const { Cell::new(None) };
    static TYPING: Cell<bool> = const { Cell::new(false) };
}

pub fn active() -> bool {
    ui_lang().is_rtl()
}

pub fn language_label(language: rewind::config::AppLanguage) -> String {
    let label = language.label();
    if active() { label.to_owned() } else { arabic::left_to_right_text(label) }
}

pub struct Start {
    layers: Vec<(LayerId, usize)>,
    on: LayerId,
    mirror: f32,
}

fn painted_layers(ctx: &egui::Context) -> Vec<LayerId> {
    let tips = PAINTED_TIPS.map(|id| LayerId::new(Order::Tooltip, Id::new(id)));
    ctx.memory(|m| m.layer_ids().chain(tips).collect())
}

fn painted(ctx: &egui::Context, layer: LayerId) -> usize {
    ctx.graphics(|g| g.get(layer).map_or(0, |list| list.next_idx().0))
}

fn whole_pixels(ctx: &egui::Context, x: f32) -> f32 {
    let ppp = ctx.pixels_per_point();
    (x * ppp).round() / ppp
}

pub fn begin_ltr(ui: &Ui, x: egui::Rangef) -> Option<Start> {
    if !active() || INSIDE.get() {
        return None;
    }
    let ctx = ui.ctx();
    let mirror = whole_pixels(ctx, x.min + x.max);
    INSIDE.set(true);
    let layers = painted_layers(ctx).into_iter().map(|l| (l, painted(ctx, l))).collect();
    Some(Start { layers, on: ui.layer_id(), mirror })
}

pub fn end_ltr(ui: &Ui, start: Option<Start>, rect: Rect) {
    let Some(start) = start else {
        return;
    };
    INSIDE.set(false);
    let ctx = ui.ctx();
    let from = |layer| start.layers.iter().find(|(l, _)| *l == layer).map_or(0, |(_, n)| *n);
    for layer in painted_layers(ctx) {
        let (from, to) = (from(layer), painted(ctx, layer));
        if layer == start.on {
            mirror_range(ctx, layer, from, start.mirror);
        } else if layer.order > start.on.order && to > from {
            carry_popup(ctx, layer, from, start.mirror);
        }
    }
    let rect = rect.intersect(ui.clip_rect());
    if rect.is_positive() {
        FOUND.with(|f| f.borrow_mut().push(Island { layer: start.on, rect, mirror: start.mirror }));
    }
}

pub fn swap_side(rect: Rect, across: egui::Rangef) -> Rect {
    if active() { mirror_rect(rect, across.min + across.max) } else { rect }
}

pub fn upright(painter: &Painter, rect: Rect, paint: impl FnOnce()) {
    if !active() || INSIDE.get() {
        paint();
        return;
    }
    let (ctx, layer) = (painter.ctx(), painter.layer_id());
    let from = painted(ctx, layer);
    INSIDE.set(true);
    paint();
    INSIDE.set(false);
    mirror_range(ctx, layer, from, whole_pixels(ctx, rect.left() + rect.right()));
}

pub fn layouter(font: FontId, color: Option<Color32>) -> impl FnMut(&Ui, &str, f32) -> Arc<Galley> {
    move |ui, text, _| {
        let color = color
            .or(ui.visuals().override_text_color)
            .unwrap_or_else(|| ui.visuals().widgets.inactive.text_color());
        let text = if active() { arabic::shape_for_typing(text) } else { text.to_owned() };
        ui.fonts(|f| f.layout_job(egui::text::LayoutJob::simple_singleline(text, font.clone(), color)))
    }
}

pub fn field(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> Response) -> Response {
    if !active() || INSIDE.get() {
        return add(ui);
    }
    let (ctx, layer) = (ui.ctx().clone(), ui.layer_id());
    let from = painted(&ctx, layer);
    let resp = add(ui);
    let arabic = ctx.graphics(|g| {
        g.get(layer).is_some_and(|list| {
            list.all_entries().skip(from).any(|s| match &s.shape {
                Shape::Text(text) => arabic::has_arabic(text.galley.text()),
                _ => false,
            })
        })
    });
    if resp.has_focus() {
        TYPING.set(arabic);
    }
    if !arabic {
        let mirror = whole_pixels(&ctx, resp.rect.left() + resp.rect.right());
        mirror_range(&ctx, layer, from, mirror);
        let rect = resp.rect.intersect(ui.clip_rect());
        FOUND.with(|f| f.borrow_mut().push(Island { layer, rect, mirror }));
    }
    resp
}

pub fn finish(ctx: &egui::Context) {
    ISLANDS.set(FOUND.take());
    let typing = TYPING.replace(false);
    if !active() {
        HELD.set(None);
        return;
    }
    ctx.data_mut(|d| d.insert_temp(Id::new("rtl_typing"), typing));
    let screen = ctx.screen_rect();
    let mirror = screen.left() + screen.right();
    let (order, moved) = ctx.memory(|m| (m.layer_ids().collect::<Vec<_>>(), m.layer_transforms.clone()));
    let mut shapes = ctx.graphics_mut(|g| g.drain(&order, &moved));
    for shape in &mut shapes {
        read_right_to_left(ctx, &mut shape.shape);
        mirror_clipped(shape, mirror);
    }
    ctx.graphics_mut(|g| {
        let list = g.entry(LayerId::background());
        for ClippedShape { clip_rect, shape } in shapes {
            list.add(clip_rect, shape);
        }
    });
    ctx.output_mut(|o| {
        if let Some(ime) = &mut o.ime {
            ime.rect = mirror_rect(ime.rect, mirror);
            ime.cursor_rect = mirror_rect(ime.cursor_rect, mirror);
        }
    });
}

pub fn mirror_input(ctx: &egui::Context, raw: &mut egui::RawInput) {
    if !active() {
        return;
    }
    let screen = raw.screen_rect.unwrap_or_else(|| ctx.screen_rect());
    let screen = screen.left() + screen.right();
    let typing = ctx.data(|d| d.get_temp::<bool>(Id::new("rtl_typing"))).unwrap_or(false);
    for event in &mut raw.events {
        match event {
            Event::PointerMoved(pos) | Event::Touch { pos, .. } => {
                let map = HELD.get().map_or_else(|| map_at(ctx, *pos, screen), |(_, map)| map);
                pos.x = map.x(pos.x, screen);
            }
            Event::PointerButton { pos, button, pressed, .. } => {
                let held = HELD.get();
                let map = held.map_or_else(|| map_at(ctx, *pos, screen), |(_, map)| map);
                if *pressed {
                    if held.is_none() {
                        HELD.set(Some((*button, map)));
                    }
                } else if held.is_some_and(|(b, _)| b == *button) {
                    HELD.set(None);
                }
                pos.x = map.x(pos.x, screen);
            }
            Event::PointerGone | Event::WindowFocused(false) => HELD.set(None),
            Event::MouseMoved(delta) | Event::MouseWheel { delta, .. } => delta.x = -delta.x,
            Event::Key { key, .. } if typing => match key {
                Key::ArrowLeft => *key = Key::ArrowRight,
                Key::ArrowRight => *key = Key::ArrowLeft,
                _ => {}
            },
            _ => {}
        }
    }
}

fn map_at(ctx: &egui::Context, pos: Pos2, screen: f32) -> Map {
    let on_top = ctx.layer_id_at(Pos2::new(Map::Mirror.x(pos.x, screen), pos.y));
    ISLANDS.with(|islands| {
        islands
            .borrow()
            .iter()
            .rev()
            .find(|i| {
                let map = Map::Island(i.mirror);
                let covered = on_top.is_some_and(|l| l != i.layer && l.order >= i.layer.order);
                !covered && i.rect.contains(Pos2::new(map.x(pos.x, screen), pos.y))
            })
            .map_or(Map::Mirror, |i| Map::Island(i.mirror))
    })
}

fn mirror_range(ctx: &egui::Context, layer: LayerId, from: usize, mirror: f32) {
    ctx.graphics_mut(|g| {
        let list = g.entry(layer);
        for i in from..list.next_idx().0 {
            list.mutate_shape(ShapeIdx(i), |s| mirror_clipped(s, mirror));
        }
    });
}

fn carry_popup(ctx: &egui::Context, layer: LayerId, from: usize, mirror: f32) {
    let screen = ctx.screen_rect();
    ctx.graphics_mut(|g| {
        let list = g.entry(layer);
        let bounds = list
            .all_entries()
            .skip(from)
            .fold(Rect::NOTHING, |all, s| all.union(s.shape.visual_bounding_rect()));
        if !bounds.is_finite() {
            return;
        }
        let left = (mirror - bounds.right()).min(screen.right() - bounds.width()).max(screen.left());
        let by = Vec2::new(left - bounds.left(), 0.0);
        let to = list.next_idx();
        list.transform_range(ShapeIdx(from), to, egui::emath::TSTransform::from_translation(by));
    });
}

fn mirror_rect(r: Rect, mirror: f32) -> Rect {
    Rect::from_min_max(
        Pos2::new(mirror - r.max.x, r.min.y),
        Pos2::new(mirror - r.min.x, r.max.y),
    )
}

fn mirror_clipped(s: &mut ClippedShape, mirror: f32) {
    s.clip_rect = mirror_rect(s.clip_rect, mirror);
    mirror_shape(&mut s.shape, mirror);
}

fn mirror_shape(shape: &mut Shape, mirror: f32) {
    let flip = |points: &mut [Pos2]| points.iter_mut().for_each(|p| p.x = mirror - p.x);
    match shape {
        Shape::Noop => {}
        Shape::Vec(shapes) => shapes.iter_mut().for_each(|s| mirror_shape(s, mirror)),
        Shape::Circle(c) => c.center.x = mirror - c.center.x,
        Shape::Ellipse(e) => e.center.x = mirror - e.center.x,
        Shape::LineSegment { points, .. } => flip(points),
        Shape::Path(path) => {
            flip(&mut path.points);
            path.points.reverse();
        }
        Shape::Rect(r) => {
            r.rect = mirror_rect(r.rect, mirror);
            std::mem::swap(&mut r.rounding.nw, &mut r.rounding.ne);
            std::mem::swap(&mut r.rounding.sw, &mut r.rounding.se);
        }
        Shape::Text(text) => mirror_text(text, mirror),
        Shape::Mesh(mesh) => mirror_mesh(mesh, mirror),
        Shape::QuadraticBezier(b) => flip(&mut b.points),
        Shape::CubicBezier(b) => flip(&mut b.points),
        Shape::Callback(c) => c.rect = mirror_rect(c.rect, mirror),
    }
}

fn mirror_mesh(mesh: &mut Mesh, mirror: f32) {
    let (mut min, mut max) = (f32::INFINITY, f32::NEG_INFINITY);
    for v in &mut mesh.vertices {
        v.pos.x = mirror - v.pos.x;
        min = min.min(v.uv.x);
        max = max.max(v.uv.x);
    }
    if mesh.texture_id != egui::TextureId::default() {
        for v in &mut mesh.vertices {
            v.uv.x = min + max - v.uv.x;
        }
    }
}

fn mirror_text(text: &mut TextShape, mirror: f32) {
    let middle = text.galley.rect.center().to_vec2();
    let mut center = text.pos + Rot2::from_angle(text.angle) * middle;
    center.x = mirror - center.x;
    text.angle = -text.angle;
    text.pos = center - Rot2::from_angle(text.angle) * middle;
    let edges = text.galley.rect.left() + text.galley.rect.right();
    let shift = |row: &Row| edges - row.rect.left() - row.rect.right();
    if text.galley.rows.iter().any(|row| shift(row).abs() > 0.01) {
        let galley = Arc::make_mut(&mut text.galley);
        let ppp = galley.pixels_per_point;
        for row in &mut galley.rows {
            let by = (shift(row) * ppp).round() / ppp;
            row.rect = row.rect.translate(Vec2::new(by, 0.0));
            row.glyphs.iter_mut().for_each(|g| g.pos.x += by);
            row.visuals.mesh.translate(Vec2::new(by, 0.0));
            row.visuals.mesh_bounds = row.visuals.mesh_bounds.translate(Vec2::new(by, 0.0));
        }
        update_bounds(galley);
    }
}

fn update_bounds(galley: &mut Galley) {
    galley.mesh_bounds = galley
        .rows
        .iter()
        .fold(Rect::NOTHING, |all, row| all.union(row.visuals.mesh_bounds));
}

fn read_right_to_left(ctx: &egui::Context, shape: &mut Shape) {
    match shape {
        Shape::Vec(shapes) => shapes.iter_mut().for_each(|s| read_right_to_left(ctx, s)),
        Shape::Text(text) if arabic::has_arabic(text.galley.text()) => {
            if arabic::is_unshaped(text.galley.text()) {
                text.galley = join_letters(ctx, &text.galley);
            }
            let galley = Arc::make_mut(&mut text.galley);
            let ppp = galley.pixels_per_point;
            galley.rows.iter_mut().for_each(|row| reorder(row, ppp));
            update_bounds(galley);
        }
        _ => {}
    }
}

fn join_letters(ctx: &egui::Context, galley: &Arc<Galley>) -> Arc<Galley> {
    let mut job = (*galley.job).clone();
    let format = job.sections.first().map_or_else(TextFormat::default, |s| s.format.clone());
    job.text = arabic::shape_arabic_forms(&job.text);
    job.sections.truncate(1);
    match job.sections.first_mut() {
        Some(section) => section.byte_range = 0..job.text.len(),
        None => job.append("", 0.0, format),
    }
    ctx.fonts(|f| f.layout_job(job))
}

fn reorder(row: &mut Row, ppp: f32) {
    let chars: Vec<char> = row.glyphs.iter().map(|g| g.chr).collect();
    if !chars.iter().any(|c| arabic::has_arabic(c.encode_utf8(&mut [0; 4]))) {
        return;
    }
    let round = |x: f32| (x * ppp).round() / ppp;
    let widths: Vec<f32> = (0..chars.len())
        .map(|i| match row.glyphs.get(i + 1) {
            Some(next) => next.pos.x - row.glyphs[i].pos.x,
            None => row.glyphs[i].advance_width,
        })
        .collect();
    let mut left = vec![0.0; chars.len()];
    let mut flipped = vec![false; chars.len()];
    let mut x = row.glyphs[0].pos.x;
    let mut middle = x;
    for (i, mirrored) in arabic::visual_order(&chars) {
        let ink = row.glyphs[i].uv_rect;
        left[i] = if arabic::is_combining_mark(chars[i]) {
            middle - ink.size.x * 0.5
        } else if mirrored {
            x + widths[i] - ink.offset.x - ink.size.x
        } else {
            x + ink.offset.x
        };
        if !arabic::is_combining_mark(chars[i]) {
            middle = left[i] + ink.size.x * 0.5;
        }
        flipped[i] = mirrored;
        x += widths[i];
    }
    let edges = row.rect.left() + row.rect.right();
    let range = row.visuals.glyph_vertex_range.clone();
    let vertices = &mut row.visuals.mesh.vertices;
    for (i, v) in vertices.iter_mut().enumerate() {
        if !range.contains(&i) {
            v.pos.x = edges - v.pos.x;
        }
    }
    let drawn = row.glyphs.iter().zip(left).zip(flipped).filter(|((g, _), _)| !g.uv_rect.is_nothing());
    for (corners, ((glyph, left), mirrored)) in vertices[range].as_chunks_mut::<4>().0.iter_mut().zip(drawn) {
        let by = round(left) - round(glyph.pos.x + glyph.uv_rect.offset.x);
        corners.iter_mut().for_each(|v| v.pos.x += by);
        if mirrored {
            for pair in corners.as_chunks_mut::<2>().0 {
                let right = pair[1].uv.x;
                pair[1].uv.x = std::mem::replace(&mut pair[0].uv.x, right);
            }
        }
    }
    row.visuals.mesh_bounds = row.visuals.mesh.calc_bounds();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rewind::config::AppLanguage;

    const WIDTH: f32 = 600.0;

    fn frame(ctx: &egui::Context, events: Vec<Event>, mut add: impl FnMut(&mut Ui)) -> Vec<ClippedShape> {
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(WIDTH, 300.0))),
            events,
            focused: true,
            ..Default::default()
        };
        mirror_input(ctx, &mut input);
        ctx.run(input, |ctx| {
            egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, &mut add);
            finish(ctx);
        })
        .shapes
    }

    fn press(pos: Pos2, pressed: bool) -> Vec<Event> {
        let button = egui::PointerButton::Primary;
        vec![
            Event::PointerMoved(pos),
            Event::PointerButton { pos, button, pressed, modifiers: Default::default() },
        ]
    }

    fn filled(shapes: &[ClippedShape], color: Color32) -> Rect {
        let found = shapes.iter().find_map(|s| match &s.shape {
            Shape::Rect(r) if r.fill == color => Some(r.rect),
            _ => None,
        });
        found.expect("painted")
    }

    #[test]
    fn only_arabic_is_mirrored_and_the_player_keeps_its_direction() {
        let menu = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(80.0, 30.0));
        let player = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(300.0, 100.0));
        let start = Rect::from_min_size(player.min, Vec2::new(40.0, 100.0));
        for lang in AppLanguage::ALL {
            set_ui_lang(lang);
            let ctx = egui::Context::default();
            let (mut menu_clicks, mut start_clicks) = (0, 0);
            let mut run = |events| {
                frame(&ctx, events, |ui| {
                    ui.painter().rect_filled(menu, 0.0, Color32::RED);
                    menu_clicks += ui.interact(menu, Id::new("menu"), Sense::click()).clicked() as i32;
                    let island = begin_ltr(ui, player.x_range());
                    ui.painter().rect_filled(start, 0.0, Color32::GREEN);
                    start_clicks += ui.interact(start, Id::new("start"), Sense::click()).clicked() as i32;
                    end_ltr(ui, island, player);
                })
            };
            run(vec![]);
            let shapes = run(vec![]);
            let (menu_at, start_at) = (filled(&shapes, Color32::RED), filled(&shapes, Color32::GREEN));
            for at in [menu_at.center(), start_at.center()] {
                run(press(at, true));
                run(press(at, false));
            }
            let (menu_left, start_left) = if lang.is_rtl() { (WIDTH - 90.0, WIDTH - 400.0) } else { (10.0, 100.0) };
            assert_eq!((menu_at.left(), start_at.left()), (menu_left, start_left), "{lang:?}");
            assert_eq!((menu_clicks, start_clicks), (1, 1), "{lang:?}");
        }
        set_ui_lang(AppLanguage::English);
    }

    #[test]
    fn arabic_rows_run_right_to_left_and_keep_latin_words() {
        set_ui_lang(AppLanguage::ArabicEgypt);
        let ctx = egui::Context::default();
        crate::setup_fonts(&ctx);
        let shapes = frame(&ctx, vec![], |ui| {
            ui.painter().text(Pos2::new(20.0, 20.0), egui::Align2::LEFT_TOP, "سجل Discord", FontId::proportional(14.0), Color32::WHITE);
        });
        set_ui_lang(AppLanguage::English);
        let text = shapes.iter().find_map(|s| match &s.shape {
            Shape::Text(t) => Some(t),
            _ => None,
        });
        let text = text.expect("painted");
        assert!((text.pos.x + text.galley.rect.right() - (WIDTH - 20.0)).abs() <= 1.0);
        let row = &text.galley.rows[0];
        let vertices = &row.visuals.mesh.vertices[row.visuals.glyph_vertex_range.clone()];
        let x: Vec<f32> = vertices.as_chunks::<4>().0.iter().map(|v| v[0].pos.x).collect();
        let (arabic, latin) = x.split_at(3);
        assert_eq!(latin.len(), 7);
        assert!(arabic.windows(2).all(|p| p[0] > p[1]), "{arabic:?}");
        assert!(latin.windows(2).all(|p| p[0] < p[1]), "{latin:?}");
        assert!(latin[6] < arabic[2]);
    }

    #[test]
    fn typed_text_puts_the_caret_where_the_click_is() {
        for typed in ["Valorant", "كليب"] {
            set_ui_lang(AppLanguage::ArabicEgypt);
            let ctx = egui::Context::default();
            crate::setup_fonts(&ctx);
            let id = Id::new("title");
            let mut text = typed.to_owned();
            let mut run = |events| {
                frame(&ctx, events, |ui| {
                    field(ui, |ui| {
                        let mut shape = layouter(FontId::proportional(14.0), None);
                        ui.add(egui::TextEdit::singleline(&mut text).id(id).desired_width(200.0).layouter(&mut shape))
                    });
                })
            };
            run(vec![]);
            let shapes = run(vec![]);
            let ink = shapes.iter().find_map(|s| match &s.shape {
                Shape::Text(t) => Some(t.visual_bounding_rect()),
                _ => None,
            });
            let ink = ink.expect("painted");
            let end = if arabic::has_arabic(typed) { ink.left() - 2.0 } else { ink.right() + 2.0 };
            run(press(Pos2::new(end, ink.center().y), true));
            run(press(Pos2::new(end, ink.center().y), false));
            set_ui_lang(AppLanguage::English);
            let caret = egui::TextEdit::load_state(&ctx, id).and_then(|s| s.cursor.char_range());
            assert_eq!(caret.map(|c| c.primary.index), Some(typed.chars().count()), "{typed}");
        }
    }

    #[test]
    fn language_names_read_correctly_in_every_language() {
        let arabic_name = AppLanguage::ArabicEgypt.label();
        set_ui_lang(AppLanguage::ArabicEgypt);
        assert_eq!(language_label(AppLanguage::ArabicEgypt), arabic_name);
        set_ui_lang(AppLanguage::English);
        let shown = language_label(AppLanguage::ArabicEgypt);
        assert!(shown.starts_with('(') && !arabic::is_unshaped(&shown), "{shown}");
        assert_eq!(language_label(AppLanguage::Deutsch), AppLanguage::Deutsch.label());
    }

    #[test]
    fn leaving_window_mid_drag_clears_held_island_mapping() {
        let menu = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(80.0, 30.0));
        let player = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(300.0, 100.0));
        set_ui_lang(AppLanguage::ArabicEgypt);
        let ctx = egui::Context::default();
        let mut hover_pos = None;
        let mut run = |events| {
            frame(&ctx, events, |ui| {
                hover_pos = ui.input(|i| i.pointer.hover_pos());
                ui.painter().rect_filled(menu, 0.0, Color32::RED);
                let _ = ui.interact(menu, Id::new("menu"), Sense::click());
                let island = begin_ltr(ui, player.x_range());
                ui.painter().rect_filled(player, 0.0, Color32::GREEN);
                let _ = ui.interact(player, Id::new("player"), Sense::click_and_drag());
                end_ltr(ui, island, player);
            })
        };
        run(vec![]);
        let shapes = run(vec![]);
        let (menu_at, player_at) = (filled(&shapes, Color32::RED), filled(&shapes, Color32::GREEN));
        run(press(player_at.center(), true));
        run(vec![Event::PointerGone]);
        run(vec![Event::PointerMoved(menu_at.center())]);
        set_ui_lang(AppLanguage::English);
        assert_eq!(hover_pos, Some(menu.center()));
    }
}
