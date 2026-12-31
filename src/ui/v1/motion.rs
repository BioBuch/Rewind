use super::*;
use egui::emath::TSTransform;
use egui::epaint::{shape_transform::adjust_colors, ClippedShape};
use egui::{LayerId, Rangef};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

pub const QUICK: f32 = 0.15;
pub const EXIT: f32 = 0.10;
pub const PAGE: f32 = 0.18;
const MOVE_SPEED: f32 = 30.0;
const CLOSE_SPEED: f32 = 40.0;

thread_local! {
    static REDUCED: Cell<bool> = const { Cell::new(false) };
    static LAYERS: RefCell<Vec<Layer>> = const { RefCell::new(Vec::new()) };
    static GRIDS: RefCell<HashMap<Id, Grid>> = RefCell::new(HashMap::new());
}

pub fn reduced() -> bool {
    REDUCED.with(|r| r.get())
}

pub fn set_reduced(reduced: bool) {
    REDUCED.with(|r| r.set(reduced));
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spring {
    pub at: f32,
    speed: f32,
}

impl Spring {
    pub fn still(at: f32) -> Self {
        Self { at, speed: 0.0 }
    }

    pub fn step(&mut self, target: f32, rest: f32, dt: f32) -> bool {
        self.step_at(MOVE_SPEED, target, rest, dt)
    }

    fn step_at(&mut self, pace: f32, target: f32, rest: f32, dt: f32) -> bool {
        let gap = self.at - target;
        let pull = (self.speed + pace * gap) * dt;
        let decay = (-pace * dt).exp();
        self.at = target + (gap + pull) * decay;
        self.speed = (self.speed - pace * pull) * decay;
        let moving = (self.at - target).abs() > rest || self.speed.abs() > rest * pace;
        if !moving {
            *self = Self::still(target);
        }
        moving
    }
}

fn advance(p: &mut f32, open: bool, dt: f32) -> bool {
    *p = if open {
        (*p + dt / QUICK).min(1.0)
    } else {
        (*p - dt / EXIT).max(0.0)
    };
    *p != f32::from(open)
}

fn elapsed(ctx: &egui::Context, last: &mut f64) -> f32 {
    let (now, dt) = ctx.input(|i| (i.time, i.stable_dt));
    let passed = (now - *last) as f32;
    *last = now;
    passed.min(dt).clamp(0.0, 0.05)
}

#[derive(Clone, Copy, Default)]
struct Fold {
    open: bool,
    turn: Spring,
    height: f32,
    time: f64,
    follow: Option<f64>,
    searched: Option<Id>,
    found: bool,
}

impl Fold {
    fn set(&mut self, open: bool) {
        self.open = open;
        self.turn = Spring::still(f32::from(open));
        self.follow = None;
    }
}

#[derive(Clone, Copy, Default)]
pub struct Follow {
    pub top: f32,
    pub bottom: f32,
    pub since: f64,
}

pub fn follow_id() -> Id {
    Id::new("fold_follow")
}

fn fold_state(ctx: &egui::Context, id: Id) -> Fold {
    ctx.data(|d| d.get_temp(id)).unwrap_or_default()
}

pub fn fold_open(ctx: &egui::Context, id: Id) -> bool {
    fold_state(ctx, id).open
}

pub fn fold_turn(ctx: &egui::Context, id: Id) -> f32 {
    let fold = fold_state(ctx, id);
    if reduced() { f32::from(fold.open) } else { fold.turn.at.clamp(0.0, 1.0) }
}

pub fn turn_fold(ctx: &egui::Context, id: Id) {
    let mut fold = fold_state(ctx, id);
    fold.open = !fold.open;
    fold.found = false;
    fold.follow = fold.open.then(|| ctx.input(|i| i.time));
    ctx.data_mut(|d| d.insert_temp(id, fold));
}

pub fn open_fold(ctx: &egui::Context, id: Id) {
    let mut fold = fold_state(ctx, id);
    if !fold.open {
        fold.set(true);
        ctx.data_mut(|d| d.insert_temp(id, fold));
    }
}

pub fn search_fold(ctx: &egui::Context, id: Id, query: &str, hit: bool) {
    let mut fold = fold_state(ctx, id);
    let last_id = Id::new("fold_search");
    let now = (!query.is_empty()).then(|| Id::new(query));
    if let Some(now) = now {
        ctx.data_mut(|d| d.insert_temp(last_id, now));
    }
    if fold.searched == now {
        return;
    }
    let last = ctx.data(|d| d.get_temp::<Id>(last_id));
    let stays = hit || (now.is_none() && fold.searched == last);
    fold.searched = now;
    if hit && !fold.open {
        fold.set(true);
        fold.found = true;
    } else if fold.found && !stays {
        fold.set(false);
        fold.found = false;
    }
    ctx.data_mut(|d| d.insert_temp(id, fold));
}

pub fn fold(ui: &mut Ui, id: Id, header: Rect, add: impl FnOnce(&mut Ui)) {
    let ctx = ui.ctx().clone();
    let mut fold = fold_state(&ctx, id);
    let dt = elapsed(&ctx, &mut fold.time);
    let moving = if reduced() {
        let mut at = fold.turn.at.clamp(0.0, 1.0);
        let moving = advance(&mut at, fold.open, dt);
        fold.turn = Spring::still(at);
        moving
    } else {
        let pace = if fold.open { MOVE_SPEED } else { CLOSE_SPEED };
        fold.turn.step_at(pace, f32::from(fold.open), 0.001, dt)
    };
    let at = fold.turn.at.clamp(0.0, 1.0);
    if fold.open || moving {
        let start = ui.cursor().min;
        let shown = if reduced() { 1.0 } else { at };
        let slide = (fold.height * (1.0 - shown)).min(24.0);
        let area = ui.available_rect_before_wrap().translate(Vec2::new(0.0, -slide));
        let mut inner = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(area).layout(*ui.layout()));
        if moving {
            let edge = start.y + fold.height * shown;
            let clip = Rect::from_x_y_ranges(ui.clip_rect().x_range(), start.y..=edge);
            inner.set_clip_rect(clip.intersect(ui.clip_rect()));
            inner.multiply_opacity(if reduced() { at } else { (at * 1.6).min(1.0) });
            ctx.data_mut(|d| {
                d.get_temp_mut_or_default::<Vec<Rect>>(Id::new("pad_animating_folds"))
                    .push(Rect::from_min_size(start, Vec2::new(ui.available_width(), fold.height.max(1.0))));
            });
        }
        add(&mut inner);
        fold.height = inner.min_rect().height();
        let gap = std::mem::take(&mut ui.spacing_mut().item_spacing.y);
        let size = Vec2::new(ui.available_width(), (fold.height + gap) * shown);
        ui.allocate_rect(Rect::from_min_size(start, size), Sense::hover());
        ui.spacing_mut().item_spacing.y = gap;
        if let Some(since) = fold.follow {
            let bottom = start.y + fold.height;
            ctx.data_mut(|d| d.insert_temp(follow_id(), Follow { top: header.top(), bottom, since }));
        }
    }
    if moving {
        ctx.request_repaint();
    } else {
        fold.follow = None;
    }
    ctx.data_mut(|d| d.insert_temp(id, fold));
}

#[derive(Clone, Copy)]
struct Swap {
    order: i32,
    side: f32,
    p: f32,
    time: f64,
}

pub fn swap(ctx: &egui::Context, id: Id, order: i32, secs: f32) -> (f32, f32) {
    let mut s = ctx.data(|d| d.get_temp::<Swap>(id)).unwrap_or(Swap {
        order,
        side: 0.0,
        p: 0.0,
        time: f64::MIN,
    });
    if s.order != order {
        s.side = (order - s.order).signum() as f32;
        s.order = order;
        s.p = 1.0 - s.p;
    }
    s.p = (s.p + elapsed(ctx, &mut s.time) / secs).min(1.0);
    if s.p < 1.0 {
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(id, s));
    (ease_out_cubic(s.p), if reduced() { 0.0 } else { s.side })
}

#[derive(Clone, Copy)]
struct Glide {
    key: Id,
    edges: [Spring; 4],
    moving: bool,
    time: f64,
    pass: u64,
}

pub fn glide(ui: &Ui, id: Id, key: impl std::hash::Hash, to: Rect) -> Rect {
    let ctx = ui.ctx();
    let key = Id::new(key);
    let pass = ctx.cumulative_pass_nr();
    let target = [to.left(), to.top(), to.right(), to.bottom()];
    let mut g = ctx
        .data(|d| d.get_temp::<Glide>(id))
        .filter(|g| g.pass + 2 >= pass)
        .unwrap_or(Glide {
            key,
            edges: target.map(Spring::still),
            moving: false,
            time: f64::MIN,
            pass,
        });
    let dt = elapsed(ctx, &mut g.time);
    g.pass = pass;
    g.moving = !reduced() && (g.moving || g.key != key);
    g.key = key;
    if g.moving {
        g.moving = false;
        for (edge, to) in g.edges.iter_mut().zip(target) {
            g.moving |= edge.step(to, 0.1, dt);
        }
        ctx.request_repaint();
    } else {
        g.edges = target.map(Spring::still);
    }
    ctx.data_mut(|d| d.insert_temp(id, g));
    let [l, t, r, b] = g.edges.map(|e| e.at);
    Rect::from_min_max(Pos2::new(l, t), Pos2::new(r, b))
}

struct Layer {
    on: LayerId,
    pivot: Option<Pos2>,
    shapes: Vec<ClippedShape>,
    p: f32,
    time: f64,
    shown: f64,
}

impl Layer {
    fn pose(&self, shape: &mut ClippedShape, screen: Rect) {
        let t = ease_out_cubic(self.p);
        adjust_colors(&mut shape.shape, move |c| {
            if *c != Color32::PLACEHOLDER {
                *c = c.gamma_multiply(t);
            }
        });
        let Some(pivot) = self.pivot.filter(|_| !reduced()) else {
            return;
        };
        if !shape.shape.visual_bounding_rect().contains_rect(screen) {
            let scale = 0.96 + 0.04 * t;
            let pose = TSTransform::new(pivot.to_vec2() * (1.0 - scale), scale);
            shape.clip_rect = pose * shape.clip_rect;
            shape.shape.transform(pose);
        }
    }
}

fn is_picture(shape: &Shape) -> bool {
    match shape {
        Shape::Callback(_) => true,
        Shape::Rect(r) => r.fill_texture_id != egui::TextureId::default(),
        _ => false,
    }
}

pub fn enter(ctx: &egui::Context, on: LayerId, pivot: Option<Pos2>) {
    LAYERS.with(|layers| {
        let mut layers = layers.borrow_mut();
        let at = layers.iter().position(|l| l.on == on).unwrap_or_else(|| {
            layers.push(Layer {
                on,
                pivot,
                shapes: Vec::new(),
                p: 0.0,
                time: f64::MIN,
                shown: 0.0,
            });
            layers.len() - 1
        });
        let layer = &mut layers[at];
        let dt = elapsed(ctx, &mut layer.time);
        layer.shown = layer.time;
        layer.pivot = pivot;
        let opening = advance(&mut layer.p, true, dt);
        let screen = ctx.screen_rect();
        ctx.graphics_mut(|g| {
            let list = g.entry(on);
            layer.shapes.clear();
            layer.shapes.extend(
                list.all_entries()
                    .filter(|s| pivot.is_some() || !is_picture(&s.shape))
                    .cloned(),
            );
            if opening {
                for i in 0..list.next_idx().0 {
                    list.mutate_shape(egui::layers::ShapeIdx(i), |s| layer.pose(s, screen));
                }
            }
        });
        if opening {
            ctx.request_repaint();
        }
    });
}

pub fn leave(ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    let screen = ctx.screen_rect();
    LAYERS.with(|layers| {
        layers.borrow_mut().retain_mut(|layer| {
            if layer.shown == now {
                return true;
            }
            let dt = elapsed(ctx, &mut layer.time);
            let leaving = advance(&mut layer.p, false, dt);
            ctx.request_repaint();
            if leaving {
                let to = LayerId::new(layer.on.order, layer.on.id.with("leaving"));
                ctx.graphics_mut(|g| {
                    let list = g.entry(to);
                    for shape in &layer.shapes {
                        let mut shape = shape.clone();
                        layer.pose(&mut shape, screen);
                        list.add(shape.clip_rect, shape.shape);
                    }
                });
            }
            leaving
        });
    });
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Move {
    x: Spring,
    y: Spring,
    shown: f32,
}

#[derive(Default)]
struct Grid {
    ids: Vec<i64>,
    cols: usize,
    cell: Vec2,
    moves: HashMap<i64, Move>,
    time: f64,
    pass: u64,
}

impl Grid {
    fn slot(&self, index: usize) -> Vec2 {
        let (row, col) = (index / self.cols, index % self.cols);
        Vec2::new(col as f32 * self.cell.x, row as f32 * self.cell.y)
    }

    fn rearrange(&mut self, ids: Vec<i64>, view: Rangef) {
        let near = |y: f32| y > view.min - self.cell.y * 2.0 && y < view.max + self.cell.y;
        let seen = |y: f32| y + self.cell.y > view.min && y < view.max;
        let old: HashMap<i64, Vec2> = self
            .ids
            .iter()
            .enumerate()
            .map(|(i, id)| (*id, self.slot(i)))
            .filter(|(_, at)| near(at.y))
            .collect();
        let shown: Vec<(i64, Vec2)> = ids
            .iter()
            .enumerate()
            .map(|(i, id)| (*id, self.slot(i)))
            .filter(|(_, at)| seen(at.y))
            .collect();
        let was_shown = old.values().filter(|at| seen(at.y)).count();
        let stay = shown
            .iter()
            .filter(|(id, _)| old.get(id).is_some_and(|at| seen(at.y)))
            .count();
        let slide = stay * 2 >= shown.len().max(was_shown);
        let mut moves = HashMap::new();
        for (id, at) in shown {
            let before = self.moves.get(&id).copied();
            let straight = |from: &&Vec2| from.x == at.x || from.y == at.y;
            let next = match old.get(&id).filter(|_| slide).filter(straight) {
                Some(from) => {
                    let mut m = before.unwrap_or(Move { shown: 1.0, ..Move::default() });
                    m.x.at += from.x - at.x;
                    m.y.at += from.y - at.y;
                    m
                }
                None => Move::default(),
            };
            if next.shown < 1.0 || next.x.at != 0.0 || next.y.at != 0.0 {
                moves.insert(id, next);
            }
        }
        self.moves = moves;
        self.ids = ids;
    }
}

pub fn grid(
    ctx: &egui::Context,
    id: Id,
    clips: &[ClipRecord],
    cols: usize,
    cell: Vec2,
    view: Rangef,
) -> HashMap<i64, (Vec2, f32)> {
    GRIDS.with(|grids| {
        let mut grids = grids.borrow_mut();
        let g = grids.entry(id).or_default();
        let pass = ctx.cumulative_pass_nr();
        let known = g.pass + 2 >= pass && g.cols == cols && (g.cell - cell).length() < 0.5;
        g.pass = pass;
        let ids = || clips.iter().map(|c| c.id);
        if !known || reduced() {
            (g.cols, g.cell) = (cols, cell);
            g.moves.clear();
        }
        if !ids().eq(g.ids.iter().copied()) {
            if known && !reduced() {
                g.rearrange(ids().collect(), view);
            } else {
                g.ids = ids().collect();
            }
        }
        let dt = elapsed(ctx, &mut g.time);
        g.moves.retain(|_, m| {
            let x = m.x.step(0.0, 0.1, dt);
            let y = m.y.step(0.0, 0.1, dt);
            advance(&mut m.shown, true, dt) || x || y
        });
        if !g.moves.is_empty() {
            ctx.request_repaint();
        }
        g.moves
            .iter()
            .map(|(id, m)| (*id, (Vec2::new(m.x.at, m.y.at), ease_out_cubic(m.shown))))
            .collect()
    })
}

#[derive(Clone, Copy)]
struct Flight {
    clip: i64,
    open: bool,
    grow: Spring,
    time: f64,
    card: Rect,
    card_time: f64,
    place: Rect,
}

#[derive(Clone, Copy)]
pub struct Flown {
    pub clip: i64,
    pub rect: Rect,
    pub card: Rect,
    pub t: f32,
    pub from_card: bool,
}

fn flight_id() -> Id {
    Id::new("v1_flight")
}

pub fn fly(ctx: &egui::Context, open: Option<i64>, at_once: bool) -> f32 {
    let target = f32::from(open.is_some());
    let last = ctx.data(|d| d.get_temp::<Flight>(flight_id()));
    let mut f = match (last, open) {
        (None, None) => return 0.0,
        (Some(f), None) => f,
        (Some(f), Some(clip)) if f.clip == clip || f.open => Flight { clip, ..f },
        (_, Some(clip)) => {
            ctx.memory_mut(|m| {
                if let Some(card) = m.focused() {
                    m.surrender_focus(card);
                }
            });
            Flight {
                clip,
                open: true,
                grow: Spring::still(0.0),
                time: ctx.input(|i| i.time),
                card: Rect::NOTHING,
                card_time: f64::MIN,
                place: Rect::NOTHING,
            }
        }
    };
    f.open = open.is_some();
    let dt = elapsed(ctx, &mut f.time);
    if at_once || reduced() {
        f.grow = Spring::still(target);
    } else if f.grow.step(target, 0.002, dt) {
        ctx.request_repaint();
    }
    ctx.data_mut(|d| {
        if open.is_none() && f.grow.at == 0.0 {
            d.remove::<Flight>(flight_id());
        } else {
            d.insert_temp(flight_id(), f);
        }
    });
    f.grow.at
}

pub fn card_flies(ctx: &egui::Context, clip: i64, card: Rect) -> bool {
    let now = ctx.input(|i| i.time);
    ctx.data_mut(|d| {
        let Some(mut f) = d.get_temp::<Flight>(flight_id()).filter(|f| f.clip == clip) else {
            return false;
        };
        (f.card, f.card_time) = (card, now);
        d.insert_temp(flight_id(), f);
        true
    })
}

pub fn flown(ctx: &egui::Context, place: Option<Rect>) -> Option<Flown> {
    let now = ctx.input(|i| i.time);
    let mut f = ctx.data(|d| d.get_temp::<Flight>(flight_id()))?;
    if let Some(place) = place {
        f.place = place;
        ctx.data_mut(|d| d.insert_temp(flight_id(), f));
        if f.grow.at == 1.0 {
            return None;
        }
    }
    let from_card = f.card_time == now;
    let rect = if from_card { f.card.lerp_towards(&f.place, f.grow.at) } else { f.place };
    Some(Flown { clip: f.clip, rect, card: f.card, t: f.grow.at, from_card })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(spring: &mut Spring, target: f32, fps: f32, secs: f32) -> bool {
        let mut moving = true;
        for _ in 0..(secs * fps).round() as usize {
            moving = spring.step(target, 0.1, 1.0 / fps);
        }
        moving
    }

    #[test]
    fn a_spring_lands_exactly_and_stops_asking_for_frames() {
        for fps in [60.0, 185.0] {
            let mut s = Spring::still(0.0);
            assert!(run(&mut s, 300.0, fps, 0.05));
            assert!(!run(&mut s, 300.0, fps, 0.4));
            assert_eq!(s, Spring::still(300.0));
        }
    }

    #[test]
    fn a_spring_is_close_after_the_move_time_and_never_overshoots() {
        let mut s = Spring::still(0.0);
        let mut last = 0.0;
        for _ in 0..41 {
            s.step(100.0, 0.1, 0.22 / 41.0);
            assert!(s.at >= last && s.at <= 100.0);
            last = s.at;
        }
        assert!(s.at > 98.0, "{}", s.at);
    }

    #[test]
    fn a_spring_looks_the_same_at_60_and_185_fps() {
        let (mut a, mut b) = (Spring::still(0.0), Spring::still(0.0));
        run(&mut a, 100.0, 60.0, 0.1);
        run(&mut b, 100.0, 180.0, 0.1);
        assert!((a.at - b.at).abs() < 0.05, "{} {}", a.at, b.at);
        assert!(a.at > 50.0);
    }

    #[test]
    fn a_spring_turns_around_without_a_jump() {
        let mut s = Spring::still(0.0);
        run(&mut s, 100.0, 185.0, 0.06);
        let before = s.at;
        s.step(0.0, 0.1, 0.0001);
        assert!((s.at - before).abs() < 1.0);
        assert!(!run(&mut s, 0.0, 185.0, 0.5));
        assert_eq!(s.at, 0.0);
    }

    #[test]
    fn progress_closes_faster_than_it_opens_and_turns_around_in_place() {
        let mut p = 0.0;
        assert!(advance(&mut p, true, QUICK * 0.5));
        assert!((p - 0.5).abs() < 0.001);
        assert!(advance(&mut p, false, EXIT * 0.25));
        assert!((p - 0.25).abs() < 0.001);
        assert!(!advance(&mut p, false, 1.0));
        assert_eq!(p, 0.0);
        assert!(!advance(&mut p, true, 1.0));
        assert_eq!(p, 1.0);
    }

    fn frame(ctx: &egui::Context, n: usize, open: Option<i64>) -> f32 {
        let input = egui::RawInput {
            time: Some(n as f64 / 60.0),
            ..Default::default()
        };
        let mut t = 0.0;
        let _ = ctx.run(input, |ctx| t = fly(ctx, open, false));
        t
    }

    #[test]
    fn switching_clips_while_one_opens_keeps_the_progress() {
        let ctx = egui::Context::default();
        for n in 0..5 {
            frame(&ctx, n, Some(1));
        }
        let before = frame(&ctx, 5, Some(1));
        assert!(before > 0.3 && before < 1.0, "{before}");
        assert!(frame(&ctx, 6, Some(2)) > before);
    }

    #[test]
    fn opening_a_clip_takes_the_keyboard_from_its_card() {
        let ctx = egui::Context::default();
        let mut kept = None;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            ctx.memory_mut(|m| m.request_focus(Id::new("card")));
            fly(ctx, Some(1), false);
            kept = ctx.memory(|m| m.focused());
        });
        assert_eq!(kept, None);
    }

    #[test]
    fn a_clip_opened_while_another_closes_starts_at_its_own_card() {
        let ctx = egui::Context::default();
        for n in 0..30 {
            frame(&ctx, n, Some(1));
        }
        assert!(frame(&ctx, 31, None) > 0.5);
        assert!(frame(&ctx, 32, Some(2)) < 0.1);
    }

    fn grid(ids: std::ops::Range<i64>) -> Grid {
        Grid {
            ids: ids.collect(),
            cols: 2,
            cell: Vec2::new(100.0, 80.0),
            ..Default::default()
        }
    }

    const VIEW: Rangef = Rangef { min: 0.0, max: 240.0 };

    #[test]
    fn cards_after_a_deleted_one_start_from_their_old_place() {
        let mut g = grid(0..100);
        g.rearrange((1..100).collect(), VIEW);
        let at = |id| g.moves.get(&id).map(|m| (m.x.at, m.y.at, m.shown));
        assert_eq!(at(1), Some((100.0, 0.0, 1.0)));
        assert_eq!(at(2), Some((0.0, 0.0, 0.0)), "a card that wraps to another row fades in");
        assert_eq!(at(50), None);
        assert!(g.moves.len() <= 8);
    }

    #[test]
    fn cards_move_up_when_a_whole_row_is_deleted() {
        let mut g = grid(0..100);
        g.rearrange((2..100).collect(), VIEW);
        assert_eq!((g.moves[&2].x.at, g.moves[&2].y.at, g.moves[&2].shown), (0.0, 80.0, 1.0));
    }

    #[test]
    fn a_card_that_moves_again_keeps_the_place_it_had_reached() {
        let mut g = grid(0..10);
        g.rearrange((1..10).collect(), VIEW);
        g.moves.get_mut(&1).unwrap().x.at = 40.0;
        g.rearrange((0..10).collect(), VIEW);
        assert_eq!(g.moves[&1].x.at, -60.0);
    }

    #[test]
    fn a_big_change_fades_instead_of_moving() {
        let mut g = grid(0..100);
        g.rearrange((60..90).collect(), VIEW);
        assert!(g.moves.values().all(|m| m.shown == 0.0 && m.x.at == 0.0 && m.y.at == 0.0));
        assert_eq!(g.moves.len(), 6);
    }

    #[test]
    fn a_filter_that_hides_most_cards_fades_instead_of_shuffling() {
        let mut g = grid(0..100);
        g.rearrange((0..100).step_by(3).collect(), VIEW);
        assert!(g.moves.values().all(|m| *m == Move::default()));
        assert_eq!(g.moves.len(), 6);
    }

    #[test]
    fn a_restored_card_fades_in_while_the_others_move() {
        let mut g = grid(1..10);
        g.rearrange((0..10).collect(), VIEW);
        assert_eq!(g.moves[&0].shown, 0.0);
        assert_eq!(g.moves[&1].x.at, -100.0);
    }

    #[test]
    fn a_section_opens_in_a_fifth_of_a_second_closes_faster_and_turns_smoothly() {
        for fps in [60.0, 185.0] {
            let run = |from: f32, to: f32, pace: f32, secs: f32| {
                let mut s = Spring::still(from);
                (0..(secs * fps) as usize).for_each(|_| {
                    s.step_at(pace, to, 0.001, 1.0 / fps);
                });
                s
            };
            assert!(run(0.0, 1.0, MOVE_SPEED, 0.05).at > 0.4);
            assert!(run(0.0, 1.0, MOVE_SPEED, 0.2).at > 0.96);
            assert!(run(1.0, 0.0, CLOSE_SPEED, 0.15).at < 0.05);
            assert!(run(1.0, 0.0, CLOSE_SPEED, 0.08).at < 1.0 - run(0.0, 1.0, MOVE_SPEED, 0.08).at);
            let mut s = run(0.0, 1.0, MOVE_SPEED, 0.05);
            let before = s.at;
            s.step_at(CLOSE_SPEED, 0.0, 0.001, 1.0 / fps);
            assert!((s.at - before).abs() < 9.0 / fps, "{fps}: {before} to {}", s.at);
        }
    }
}
