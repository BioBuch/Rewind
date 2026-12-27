use egui::{
    Color32, FontId, Mesh, Painter, Pos2, Rect, Rounding, Shape, Stroke, TextureHandle, TextureId,
    Vec2,
};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

#[derive(Debug, Clone, Copy)]
pub enum UiIcon {
    ChevronLeft,
    ChevronRight,
    ChevronDown,
    Check,
    Home,
    Library,
    StarOutline,
    StarFilled,
    Folder,
    Gear,
    Search,
    Close,
    Bell,
    Minimize,
    Maximize,
    Clock,
    Monitor,
    Codec,
    Bitrate,
    Speaker,
    Mic,
    AudioTracks,
    Trash,
    Database,
    Palette,
    Grid,
    List,
    Play,
    Pause,
    Scissors,
    CropFrame,
    Keycap,
    Link,
    Edit,
    Gamepad,
    Bookmark,
}

pub fn paint_fluent_background(
    ctx: &egui::Context,
    accent_color: Color32,
    bg_tex: Option<&TextureHandle>,
    _ambient_tint: Option<Color32>,
    brightness_pct: u32,
) {
    let rect = ctx.screen_rect();
    let painter = ctx.layer_painter(egui::LayerId::background());
    if let Some(tex) = bg_tex {
        painter.rect_filled(rect, Rounding::ZERO, Color32::BLACK);
        let [tw, th] = tex.size();
        let tex_ar = (tw.max(1) as f32) / (th.max(1) as f32);
        let win_ar = (rect.width().max(1.0)) / (rect.height().max(1.0));
        let uv = if tex_ar > win_ar {
            let half = (win_ar / tex_ar) * 0.5;
            Rect::from_min_max(Pos2::new(0.5 - half, 0.0), Pos2::new(0.5 + half, 1.0))
        } else {
            let half = (tex_ar / win_ar) * 0.5;
            Rect::from_min_max(Pos2::new(0.0, 0.5 - half), Pos2::new(1.0, 0.5 + half))
        };
        let b = ((brightness_pct.clamp(5, 100) as f32 / 100.0) * 255.0)
            .round()
            .clamp(12.0, 255.0) as u8;
        painter.image(tex.id(), rect, uv, Color32::from_rgb(b, b, b));

        let mut mesh = Mesh::default();
        mesh.colored_vertex(rect.left_top(), Color32::from_rgba_unmultiplied(0, 0, 0, 55));
        mesh.colored_vertex(rect.right_top(), Color32::from_rgba_unmultiplied(0, 0, 0, 40));
        mesh.colored_vertex(rect.right_bottom(), Color32::from_rgba_unmultiplied(0, 0, 0, 25));
        mesh.colored_vertex(rect.left_bottom(), Color32::from_rgba_unmultiplied(0, 0, 0, 50));
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(mesh);
        return;
    }

    let base = Color32::from_rgb(12, 12, 14);
    let ac = accent_color;
    let tl = Color32::from_rgb(
        (base.r() as u16 + (ac.r() as u16 / 10)) as u8,
        (base.g() as u16 + (ac.g() as u16 / 10)) as u8,
        (base.b() as u16 + (ac.b() as u16 / 10)) as u8,
    );
    let tr = Color32::from_rgb(18, 18, 20);
    let br = Color32::from_rgb(10, 10, 12);
    let bl = Color32::from_rgb(14, 14, 16);

    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.left_top(), tl);
    mesh.colored_vertex(rect.right_top(), tr);
    mesh.colored_vertex(rect.right_bottom(), br);
    mesh.colored_vertex(rect.left_bottom(), bl);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

pub fn paint_empty_thumb_surface(painter: &Painter, rect: Rect, rounding: Rounding) {
    painter.rect_filled(rect, rounding, Color32::from_rgb(22, 22, 24));
    let phase = (painter.ctx().input(|i| i.time) as f32 * 0.85) % 1.8 - 0.4;
    let band_w = rect.width() * 0.38;
    let bx = rect.left() + phase * rect.width();
    let shimmer_r = Rect::from_min_max(
        Pos2::new(bx - band_w * 0.5, rect.top()),
        Pos2::new(bx + band_w * 0.5, rect.bottom()),
    )
    .intersect(rect);
    if shimmer_r.width() > 1.0 {
        painter.with_clip_rect(rect).rect_filled(
            shimmer_r,
            rounding,
            Color32::from_rgba_unmultiplied(255, 255, 255, 11),
        );
    }
    painter
        .ctx()
        .request_repaint_after(std::time::Duration::from_millis(33));
    let c = rect.center();
    let r = (rect.height() * 0.16).clamp(10.0, 20.0);
    painter.circle_stroke(c, r, Stroke::new(1.4_f32, Color32::from_rgb(74, 74, 78)));
    paint_icon(
        painter,
        Rect::from_center_size(c, Vec2::splat(r * 1.1)),
        UiIcon::Play,
        Color32::from_rgb(128, 128, 134),
    );
}

pub fn paint_game_badge_initial(painter: &Painter, rect: Rect, game_name: &str, accent: Color32) {
    let rad = rect.width().min(rect.height()) * 0.5;
    painter.circle_filled(rect.center(), rad, Color32::from_rgb(28, 28, 30));
    painter.circle_stroke(rect.center(), rad, Stroke::new(1.0_f32, Color32::from_rgb(54, 54, 58)));
    let ch = game_name
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .unwrap_or('G');
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        ch.to_string(),
        FontId::proportional((rect.height() * 0.62).clamp(9.0, 14.0)),
        accent,
    );
}

pub fn paint_medal_icon(painter: &Painter, rect: Rect, icon: UiIcon, color: Color32) {
    let draw = || draw_medal_icon(painter, rect, icon, color);
    match icon {
        UiIcon::ChevronLeft | UiIcon::ChevronRight => draw(),
        _ => crate::ui::rtl::upright(painter, rect, draw),
    }
}

fn draw_medal_icon(painter: &Painter, rect: Rect, icon: UiIcon, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.5;
    let cutout = Color32::from_rgb(0x0E, 0x0E, 0x10);
    match icon {
        UiIcon::Home => {
            let w = s * 0.84;
            let h = s * 0.78;
            let pts = vec![
                Pos2::new(c.x, c.y - h * 0.96),
                Pos2::new(c.x + w, c.y - h * 0.14),
                Pos2::new(c.x + w * 0.78, c.y - h * 0.14),
                Pos2::new(c.x + w * 0.78, c.y + h * 0.88),
                Pos2::new(c.x + w * 0.24, c.y + h * 0.88),
                Pos2::new(c.x + w * 0.24, c.y + h * 0.24),
                Pos2::new(c.x - w * 0.24, c.y + h * 0.24),
                Pos2::new(c.x - w * 0.24, c.y + h * 0.88),
                Pos2::new(c.x - w * 0.78, c.y + h * 0.88),
                Pos2::new(c.x - w * 0.78, c.y - h * 0.14),
                Pos2::new(c.x - w, c.y - h * 0.14),
            ];
            painter.add(Shape::convex_polygon(
                vec![
                    pts[0],
                    pts[1],
                    pts[9],
                ],
                color,
                Stroke::NONE,
            ));
            let body = Rect::from_min_max(
                Pos2::new(c.x - w * 0.78, c.y - h * 0.16),
                Pos2::new(c.x + w * 0.78, c.y + h * 0.88),
            );
            painter.rect_filled(
                body,
                Rounding {
                    nw: 0.0,
                    ne: 0.0,
                    sw: 2.0,
                    se: 2.0,
                },
                color,
            );
            let door = Rect::from_min_max(
                Pos2::new(c.x - w * 0.23, c.y + h * 0.26),
                Pos2::new(c.x + w * 0.23, c.y + h * 0.90),
            );
            painter.rect_filled(
                door,
                Rounding {
                    nw: 1.5,
                    ne: 1.5,
                    sw: 0.0,
                    se: 0.0,
                },
                cutout,
            );
        }
        UiIcon::Library => {
            let full = Rect::from_center_size(c, Vec2::new(s * 1.62, s * 1.42));
            let gap_y = full.top() + full.height() * 0.34;
            let top_r = Rect::from_min_max(full.min, Pos2::new(full.right(), gap_y - 0.8));
            let bot_r = Rect::from_min_max(Pos2::new(full.left(), gap_y + 0.8), full.max);
            painter.rect_filled(
                top_r,
                Rounding {
                    nw: 2.2,
                    ne: 2.2,
                    sw: 0.0,
                    se: 0.0,
                },
                color,
            );
            painter.rect_filled(
                bot_r,
                Rounding {
                    nw: 0.0,
                    ne: 0.0,
                    sw: 2.2,
                    se: 2.2,
                },
                color,
            );
            for frac in [0.34_f32, 0.68_f32] {
                let x = top_r.left() + top_r.width() * frac;
                painter.line_segment(
                    [Pos2::new(x + 1.4, top_r.top()), Pos2::new(x - 1.4, top_r.bottom())],
                    Stroke::new(1.5_f32, cutout),
                );
            }
        }
        UiIcon::StarFilled => {
            let mut pts = Vec::with_capacity(10);
            for i in 0..10 {
                let r = if i % 2 == 0 { s * 0.92 } else { s * 0.42 };
                let a = -FRAC_PI_2 + (i as f32) * (TAU / 10.0);
                pts.push(Pos2::new(c.x + r * a.cos(), c.y + r * a.sin()));
            }
            painter.add(Shape::convex_polygon(
                vec![pts[0], pts[2], pts[4], pts[6], pts[8]],
                color,
                Stroke::NONE,
            ));
            for i in 0..5 {
                let tip = pts[i * 2];
                let prev = pts[(i * 2 + 9) % 10];
                let next = pts[i * 2 + 1];
                painter.add(Shape::convex_polygon(vec![tip, next, prev], color, Stroke::NONE));
            }
        }
        UiIcon::StarOutline => {
            paint_icon_stroke(painter, rect, UiIcon::StarOutline, color, (s * 0.21).clamp(1.5, 2.1));
        }
        UiIcon::Folder => {
            let w = s * 1.62;
            let h = s * 1.32;
            let body = Rect::from_center_size(c + Vec2::new(0.0, s * 0.08), Vec2::new(w, h * 0.78));
            let tab = Rect::from_min_size(
                Pos2::new(body.left(), body.top() - h * 0.20),
                Vec2::new(w * 0.44, h * 0.26),
            );
            painter.rect_filled(tab, Rounding::same(2.0), color);
            painter.rect_filled(body, Rounding::same(2.4), color);
        }
        UiIcon::Gear => {
            let r_outer = s * 0.62;
            painter.circle_filled(c, r_outer, color);
            for i in 0..8 {
                let a = (i as f32) * (TAU / 8.0);
                let p = Pos2::new(c.x + s * 0.76 * a.cos(), c.y + s * 0.76 * a.sin());
                painter.circle_filled(p, (s * 0.21).max(1.5), color);
            }
            painter.circle_filled(c, (s * 0.28).max(2.0), cutout);
        }
        UiIcon::Edit => {
            let scr = Rect::from_center_size(
                c - Vec2::new(0.0, s * 0.18),
                Vec2::new(s * 1.56, s * 1.12),
            );
            painter.rect_filled(scr, Rounding::same(2.6), color);
            let d = s * 0.28;
            painter.add(Shape::convex_polygon(
                vec![
                    Pos2::new(scr.center().x - d * 0.55, scr.center().y - d * 0.78),
                    Pos2::new(scr.center().x + d * 0.85, scr.center().y),
                    Pos2::new(scr.center().x - d * 0.55, scr.center().y + d * 0.78),
                ],
                cutout,
                Stroke::NONE,
            ));
            let bar_y = scr.bottom() + s * 0.28;
            painter.line_segment(
                [Pos2::new(scr.left() + 1.0, bar_y), Pos2::new(scr.left() + scr.width() * 0.34, bar_y)],
                Stroke::new(2.0_f32, color),
            );
            painter.line_segment(
                [Pos2::new(scr.left() + scr.width() * 0.48, bar_y), Pos2::new(scr.right() - 1.0, bar_y)],
                Stroke::new(2.0_f32, color),
            );
        }
        UiIcon::Trash => {
            let lid_y = c.y - s * 0.52;
            painter.line_segment(
                [Pos2::new(c.x - s * 0.72, lid_y), Pos2::new(c.x + s * 0.72, lid_y)],
                Stroke::new(1.8_f32, color),
            );
            let cap = Rect::from_center_size(
                Pos2::new(c.x, lid_y - s * 0.18),
                Vec2::new(s * 0.58, s * 0.20),
            );
            painter.rect_filled(cap, Rounding::same(1.0), color);
            let can = Rect::from_min_max(
                Pos2::new(c.x - s * 0.56, lid_y + s * 0.16),
                Pos2::new(c.x + s * 0.56, c.y + s * 0.82),
            );
            painter.rect_filled(
                can,
                Rounding {
                    nw: 0.5,
                    ne: 0.5,
                    sw: 2.5,
                    se: 2.5,
                },
                color,
            );
            for dx in [-s * 0.24, 0.0, s * 0.24] {
                painter.line_segment(
                    [
                        Pos2::new(c.x + dx, can.top() + can.height() * 0.22),
                        Pos2::new(c.x + dx, can.bottom() - can.height() * 0.22),
                    ],
                    Stroke::new(1.2_f32, cutout),
                );
            }
        }
        UiIcon::Codec => {
            let r = Rect::from_center_size(c, Vec2::new(s * 1.46, s * 1.32));
            painter.rect_stroke(r, Rounding::same(2.4), Stroke::new(1.8_f32, color));
            let inner = r.shrink(s * 0.34);
            painter.rect_filled(inner, Rounding::same(1.2), color);
        }
        _ => {
            paint_icon_stroke(painter, rect, icon, color, (s * 0.19).clamp(1.5, 2.1));
        }
    }
}

pub fn paint_icon(painter: &Painter, rect: Rect, icon: UiIcon, color: Color32) {
    let s = rect.width().min(rect.height()) * 0.5;
    paint_icon_stroke(painter, rect, icon, color, (s * 0.16).clamp(1.2, 2.0));
}

pub fn paint_icon_stroke(
    painter: &Painter,
    rect: Rect,
    icon: UiIcon,
    color: Color32,
    width: f32,
) {
    let draw = || draw_icon_stroke(painter, rect, icon, color, width);
    match icon {
        UiIcon::ChevronLeft | UiIcon::ChevronRight => draw(),
        _ => crate::ui::rtl::upright(painter, rect, draw),
    }
}

fn draw_icon_stroke(painter: &Painter, rect: Rect, icon: UiIcon, color: Color32, width: f32) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.5;
    let stroke = Stroke::new(width, color);

    match icon {
        UiIcon::ChevronLeft => {
            let d = s * 0.45;
            painter.line_segment(
                [Pos2::new(c.x + d * 0.5, c.y - d), Pos2::new(c.x - d * 0.5, c.y)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(c.x - d * 0.5, c.y), Pos2::new(c.x + d * 0.5, c.y + d)],
                stroke,
            );
        }
        UiIcon::ChevronRight => {
            let d = s * 0.45;
            painter.line_segment(
                [Pos2::new(c.x - d * 0.5, c.y - d), Pos2::new(c.x + d * 0.5, c.y)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(c.x + d * 0.5, c.y), Pos2::new(c.x - d * 0.5, c.y + d)],
                stroke,
            );
        }
        UiIcon::ChevronDown => {
            let d = s * 0.45;
            painter.line_segment(
                [Pos2::new(c.x - d, c.y - d * 0.35), Pos2::new(c.x, c.y + d * 0.45)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(c.x, c.y + d * 0.45), Pos2::new(c.x + d, c.y - d * 0.35)],
                stroke,
            );
        }
        UiIcon::Check => {
            let d = s * 0.6;
            painter.line_segment(
                [Pos2::new(c.x - d * 0.85, c.y + d * 0.05), Pos2::new(c.x - d * 0.15, c.y + d * 0.7)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(c.x - d * 0.15, c.y + d * 0.7), Pos2::new(c.x + d * 0.95, c.y - d * 0.6)],
                stroke,
            );
        }
        UiIcon::Home => {
            let w = s * 0.76;
            let h = s * 0.72;
            let pts = vec![
                Pos2::new(c.x, c.y - h),
                Pos2::new(c.x + w, c.y - h * 0.15),
                Pos2::new(c.x + w * 0.78, c.y - h * 0.15),
                Pos2::new(c.x + w * 0.78, c.y + h * 0.85),
                Pos2::new(c.x - w * 0.78, c.y + h * 0.85),
                Pos2::new(c.x - w * 0.78, c.y - h * 0.15),
                Pos2::new(c.x - w, c.y - h * 0.15),
            ];
            painter.add(Shape::closed_line(pts, stroke));
            let door = Rect::from_min_max(
                Pos2::new(c.x - w * 0.22, c.y + h * 0.2),
                Pos2::new(c.x + w * 0.22, c.y + h * 0.85),
            );
            painter.rect_stroke(door, Rounding::same(1.0), stroke);
        }
        UiIcon::Library => {
            let r = Rect::from_center_size(c, Vec2::new(s * 1.45, s * 1.25));
            painter.rect_stroke(r, Rounding::same(2.0), stroke);
            let y_top = r.top() + r.height() * 0.34;
            painter.line_segment([Pos2::new(r.left(), y_top), Pos2::new(r.right(), y_top)], stroke);
            painter.line_segment(
                [
                    Pos2::new(r.left() + r.width() * 0.35, r.top()),
                    Pos2::new(r.left() + r.width() * 0.2, y_top),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(r.left() + r.width() * 0.7, r.top()),
                    Pos2::new(r.left() + r.width() * 0.55, y_top),
                ],
                stroke,
            );
        }
        UiIcon::StarOutline | UiIcon::StarFilled => {
            let mut pts = Vec::with_capacity(10);
            let outer = s * 0.84;
            let inner = s * 0.38;
            for i in 0..10 {
                let rad = if i % 2 == 0 { outer } else { inner };
                let ang = -FRAC_PI_2 + (i as f32) * (PI / 5.0);
                pts.push(Pos2::new(c.x + ang.cos() * rad, c.y + ang.sin() * rad));
            }
            if matches!(icon, UiIcon::StarFilled) {
                let mut mesh = Mesh::default();
                mesh.colored_vertex(c, color);
                for p in &pts {
                    mesh.colored_vertex(*p, color);
                }
                for i in 0..10u32 {
                    let next = if i + 1 == 10 { 1 } else { i + 2 };
                    mesh.add_triangle(0, i + 1, next);
                }
                painter.add(Shape::mesh(mesh));
            } else {
                painter.add(Shape::closed_line(pts, stroke));
            }
        }
        UiIcon::Folder => {
            let w = s * 0.82;
            let h = s * 0.65;
            let pts = vec![
                Pos2::new(c.x - w, c.y - h * 0.85),
                Pos2::new(c.x - w * 0.2, c.y - h * 0.85),
                Pos2::new(c.x, c.y - h * 0.48),
                Pos2::new(c.x + w, c.y - h * 0.48),
                Pos2::new(c.x + w, c.y + h * 0.85),
                Pos2::new(c.x - w, c.y + h * 0.85),
            ];
            painter.add(Shape::closed_line(pts, stroke));
        }
        UiIcon::Gear => {
            let teeth = 8_usize;
            let mut pts = Vec::with_capacity(teeth * 4);
            let outer_r = s * 0.94;
            let root_r = s * 0.68;
            let step = TAU / (teeth as f32);
            for i in 0..teeth {
                let base = (i as f32) * step - FRAC_PI_2;
                let a0 = base - step * 0.24;
                let a1 = base - step * 0.14;
                let a2 = base + step * 0.14;
                let a3 = base + step * 0.24;
                pts.push(Pos2::new(c.x + a0.cos() * root_r, c.y + a0.sin() * root_r));
                pts.push(Pos2::new(c.x + a1.cos() * outer_r, c.y + a1.sin() * outer_r));
                pts.push(Pos2::new(c.x + a2.cos() * outer_r, c.y + a2.sin() * outer_r));
                pts.push(Pos2::new(c.x + a3.cos() * root_r, c.y + a3.sin() * root_r));
            }
            painter.add(Shape::closed_line(pts, Stroke::new(stroke.width * 0.95, color)));
            painter.circle_stroke(c, s * 0.34, stroke);
        }
        UiIcon::Search => {
            let center = Pos2::new(c.x - s * 0.14, c.y - s * 0.14);
            let r = s * 0.52;
            painter.circle_stroke(center, r, stroke);
            let handle_start = Pos2::new(center.x + r * 0.72, center.y + r * 0.72);
            let handle_end = Pos2::new(c.x + s * 0.82, c.y + s * 0.82);
            painter.line_segment([handle_start, handle_end], stroke);
        }
        UiIcon::Close => {
            let d = s * 0.52;
            painter.line_segment([Pos2::new(c.x - d, c.y - d), Pos2::new(c.x + d, c.y + d)], stroke);
            painter.line_segment([Pos2::new(c.x + d, c.y - d), Pos2::new(c.x - d, c.y + d)], stroke);
        }
        UiIcon::Bell => {
            let w = s * 0.65;
            let h = s * 0.68;
            let pts = vec![
                Pos2::new(c.x - w * 0.7, c.y + h * 0.45),
                Pos2::new(c.x - w * 0.52, c.y - h * 0.45),
                Pos2::new(c.x, c.y - h * 0.75),
                Pos2::new(c.x + w * 0.52, c.y - h * 0.45),
                Pos2::new(c.x + w * 0.7, c.y + h * 0.45),
            ];
            painter.add(Shape::closed_line(pts, stroke));
            painter.line_segment(
                [Pos2::new(c.x - w * 0.88, c.y + h * 0.45), Pos2::new(c.x + w * 0.88, c.y + h * 0.45)],
                stroke,
            );
            painter.circle_filled(Pos2::new(c.x, c.y + h * 0.82), 1.4, color);
        }
        UiIcon::Minimize => {
            let d = s * 0.62;
            painter.line_segment([Pos2::new(c.x - d, c.y), Pos2::new(c.x + d, c.y)], stroke);
        }
        UiIcon::Maximize => {
            let r = Rect::from_center_size(c, Vec2::splat(s * 1.05));
            painter.rect_stroke(r, Rounding::same(1.5), stroke);
        }
        UiIcon::Clock => {
            painter.circle_stroke(c, s * 0.76, stroke);
            painter.line_segment([c, Pos2::new(c.x, c.y - s * 0.42)], stroke);
            painter.line_segment([c, Pos2::new(c.x + s * 0.34, c.y + s * 0.16)], stroke);
        }
        UiIcon::Monitor => {
            let r = Rect::from_center_size(Pos2::new(c.x, c.y - s * 0.12), Vec2::new(s * 1.45, s * 1.0));
            painter.rect_stroke(r, Rounding::same(2.0), stroke);
            painter.line_segment(
                [Pos2::new(c.x - s * 0.4, c.y + s * 0.65), Pos2::new(c.x + s * 0.4, c.y + s * 0.65)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(c.x, c.y + s * 0.38), Pos2::new(c.x, c.y + s * 0.65)],
                stroke,
            );
        }
        UiIcon::Codec => {
            let r = Rect::from_center_size(c, Vec2::splat(s * 1.25));
            painter.rect_stroke(r, Rounding::same(2.0), stroke);
            let inner = Rect::from_center_size(c, Vec2::splat(s * 0.58));
            painter.rect_stroke(inner, Rounding::same(1.0), stroke);
        }
        UiIcon::Bitrate => {
            let pts = vec![
                Pos2::new(c.x + s * 0.18, c.y - s * 0.8),
                Pos2::new(c.x - s * 0.45, c.y + s * 0.08),
                Pos2::new(c.x + s * 0.05, c.y + s * 0.08),
                Pos2::new(c.x - s * 0.18, c.y + s * 0.8),
                Pos2::new(c.x + s * 0.45, c.y - s * 0.08),
                Pos2::new(c.x - s * 0.05, c.y - s * 0.08),
            ];
            painter.add(Shape::closed_line(pts, stroke));
        }
        UiIcon::Speaker => {
            let cone = vec![
                Pos2::new(c.x - s * 0.65, c.y - s * 0.25),
                Pos2::new(c.x - s * 0.25, c.y - s * 0.25),
                Pos2::new(c.x + s * 0.22, c.y - s * 0.62),
                Pos2::new(c.x + s * 0.22, c.y + s * 0.62),
                Pos2::new(c.x - s * 0.25, c.y + s * 0.25),
                Pos2::new(c.x - s * 0.65, c.y + s * 0.25),
            ];
            painter.add(Shape::closed_line(cone, stroke));
            painter.line_segment(
                [Pos2::new(c.x + s * 0.52, c.y - s * 0.32), Pos2::new(c.x + s * 0.52, c.y + s * 0.32)],
                stroke,
            );
        }
        UiIcon::Mic => {
            let capsule = Rect::from_center_size(Pos2::new(c.x, c.y - s * 0.18), Vec2::new(s * 0.6, s * 0.92));
            painter.rect_stroke(capsule, Rounding::same(s * 0.3), stroke);
            painter.line_segment(
                [Pos2::new(c.x, c.y + s * 0.42), Pos2::new(c.x, c.y + s * 0.78)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(c.x - s * 0.38, c.y + s * 0.78), Pos2::new(c.x + s * 0.38, c.y + s * 0.78)],
                stroke,
            );
        }
        UiIcon::AudioTracks => {
            for (dy, knob_x) in [(-0.34, 0.28), (0.34, -0.28)] {
                let y = c.y + s * dy;
                painter.line_segment([Pos2::new(c.x - s * 0.72, y), Pos2::new(c.x + s * 0.72, y)], stroke);
                painter.circle_filled(Pos2::new(c.x + s * knob_x, y), s * 0.19, color);
            }
        }
        UiIcon::Trash => {
            let body = Rect::from_center_size(Pos2::new(c.x, c.y + s * 0.14), Vec2::new(s * 0.92, s * 1.05));
            painter.rect_stroke(body, Rounding::same(1.5), stroke);
            painter.line_segment(
                [Pos2::new(c.x - s * 0.65, c.y - s * 0.42), Pos2::new(c.x + s * 0.65, c.y - s * 0.42)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(c.x - s * 0.25, c.y - s * 0.65), Pos2::new(c.x + s * 0.25, c.y - s * 0.65)],
                stroke,
            );
        }
        UiIcon::Database => {
            let r1 = Rect::from_center_size(Pos2::new(c.x, c.y - s * 0.35), Vec2::new(s * 1.25, s * 0.55));
            let r2 = Rect::from_center_size(Pos2::new(c.x, c.y + s * 0.35), Vec2::new(s * 1.25, s * 0.55));
            painter.rect_stroke(r1, Rounding::same(s * 0.25), stroke);
            painter.rect_stroke(r2, Rounding::same(s * 0.25), stroke);
        }
        UiIcon::Palette => {
            painter.circle_stroke(c, s * 0.74, stroke);
            for (dx, dy) in [(-0.3, -0.22), (0.28, -0.24), (-0.24, 0.26), (0.22, 0.22)] {
                painter.circle_filled(Pos2::new(c.x + s * dx, c.y + s * dy), 1.5, color);
            }
        }
        UiIcon::Grid => {
            let q = s * 0.56;
            let sz = Vec2::splat(s * 0.46);
            for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let r = Rect::from_center_size(Pos2::new(c.x + dx * q * 0.6, c.y + dy * q * 0.6), sz);
                painter.rect_stroke(r, Rounding::same(1.5), stroke);
            }
        }
        UiIcon::List => {
            for dy in [-0.45, 0.0, 0.45] {
                let y = c.y + s * dy;
                painter.line_segment(
                    [Pos2::new(c.x - s * 0.68, y), Pos2::new(c.x + s * 0.68, y)],
                    stroke,
                );
            }
        }
        UiIcon::Play => {
            let tri = vec![
                Pos2::new(c.x - s * 0.45, c.y - s * 0.65),
                Pos2::new(c.x + s * 0.65, c.y),
                Pos2::new(c.x - s * 0.45, c.y + s * 0.65),
            ];
            painter.add(Shape::convex_polygon(tri, color, Stroke::NONE));
        }
        UiIcon::Pause => {
            let bar_w = (s * 0.34).max(2.2);
            let bar_h = s * 1.18;
            let l_rect = Rect::from_center_size(Pos2::new(c.x - s * 0.32, c.y), Vec2::new(bar_w, bar_h));
            let r_rect = Rect::from_center_size(Pos2::new(c.x + s * 0.32, c.y), Vec2::new(bar_w, bar_h));
            painter.rect_filled(l_rect, Rounding::same(1.0), color);
            painter.rect_filled(r_rect, Rounding::same(1.0), color);
        }
        UiIcon::Scissors => {
            let r = (s * 0.25).max(2.0);
            painter.circle_stroke(Pos2::new(c.x - s * 0.42, c.y - s * 0.36), r, stroke);
            painter.circle_stroke(Pos2::new(c.x - s * 0.42, c.y + s * 0.36), r, stroke);
            painter.line_segment(
                [Pos2::new(c.x - s * 0.2, c.y - s * 0.25), Pos2::new(c.x + s * 0.62, c.y + s * 0.36)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(c.x - s * 0.2, c.y + s * 0.25), Pos2::new(c.x + s * 0.62, c.y - s * 0.36)],
                stroke,
            );
        }
        UiIcon::CropFrame => {
            let m = s * 0.64;
            let k = s * 0.30;
            // Top-left
            painter.line_segment([Pos2::new(c.x - m, c.y - m + k), Pos2::new(c.x - m, c.y - m)], stroke);
            painter.line_segment([Pos2::new(c.x - m, c.y - m), Pos2::new(c.x - m + k, c.y - m)], stroke);
            // Top-right
            painter.line_segment([Pos2::new(c.x + m - k, c.y - m), Pos2::new(c.x + m, c.y - m)], stroke);
            painter.line_segment([Pos2::new(c.x + m, c.y - m), Pos2::new(c.x + m, c.y - m + k)], stroke);
            // Bottom-right
            painter.line_segment([Pos2::new(c.x + m, c.y + m - k), Pos2::new(c.x + m, c.y + m)], stroke);
            painter.line_segment([Pos2::new(c.x + m, c.y + m), Pos2::new(c.x + m - k, c.y + m)], stroke);
            // Bottom-left
            painter.line_segment([Pos2::new(c.x - m + k, c.y + m), Pos2::new(c.x - m, c.y + m)], stroke);
            painter.line_segment([Pos2::new(c.x - m, c.y + m), Pos2::new(c.x - m, c.y + m - k)], stroke);
            painter.circle_filled(c, (s * 0.14).max(1.5), color);
        }
        UiIcon::Keycap => {
            let r = Rect::from_center_size(c, Vec2::splat(s * 1.32));
            painter.rect_stroke(r, Rounding::same((s * 0.28).max(2.0)), stroke);
            painter.line_segment(
                [Pos2::new(c.x - s * 0.26, c.y + s * 0.18), Pos2::new(c.x + s * 0.26, c.y + s * 0.18)],
                stroke,
            );
        }
        UiIcon::Link => {
            painter.line_segment(
                [Pos2::new(c.x - s * 0.22, c.y + s * 0.22), Pos2::new(c.x + s * 0.22, c.y - s * 0.22)],
                stroke,
            );
            let r1 = Rect::from_center_size(Pos2::new(c.x - s * 0.32, c.y + s * 0.32), Vec2::splat(s * 0.62));
            let r2 = Rect::from_center_size(Pos2::new(c.x + s * 0.32, c.y - s * 0.32), Vec2::splat(s * 0.62));
            painter.rect_stroke(r1, Rounding::same(s * 0.24), stroke);
            painter.rect_stroke(r2, Rounding::same(s * 0.24), stroke);
        }
        UiIcon::Edit => {
            let tip = Pos2::new(c.x - s * 0.65, c.y + s * 0.65);
            let top = Pos2::new(c.x + s * 0.45, c.y - s * 0.45);
            painter.line_segment(
                [Pos2::new(c.x - s * 0.3, c.y + s * 0.65), Pos2::new(c.x + s * 0.7, c.y - s * 0.35)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(c.x - s * 0.65, c.y + s * 0.3), Pos2::new(c.x + s * 0.35, c.y - s * 0.7)],
                stroke,
            );
            painter.line_segment([tip, Pos2::new(c.x - s * 0.65, c.y + s * 0.3)], stroke);
            painter.line_segment([tip, Pos2::new(c.x - s * 0.3, c.y + s * 0.65)], stroke);
            painter.line_segment(
                [Pos2::new(c.x + s * 0.35, c.y - s * 0.7), Pos2::new(c.x + s * 0.7, c.y - s * 0.35)],
                stroke,
            );
            let _ = top;
        }
        UiIcon::Gamepad => {
            let cut = Color32::from_rgb(20, 20, 22);
            let body = Rect::from_center_size(
                Pos2::new(c.x, c.y - s * 0.08),
                Vec2::new(s * 1.48, s * 0.88),
            );
            painter.circle_filled(Pos2::new(c.x - s * 0.56, c.y + s * 0.24), s * 0.34, color);
            painter.circle_filled(Pos2::new(c.x + s * 0.56, c.y + s * 0.24), s * 0.34, color);
            painter.rect_filled(body, Rounding::same(s * 0.42), color);
            let d = s * 0.22;
            let dc = Pos2::new(c.x - s * 0.36, c.y - s * 0.06);
            let ds = Stroke::new((s * 0.14).max(1.2), cut);
            painter.line_segment([Pos2::new(dc.x - d, dc.y), Pos2::new(dc.x + d, dc.y)], ds);
            painter.line_segment([Pos2::new(dc.x, dc.y - d), Pos2::new(dc.x, dc.y + d)], ds);
            let br = (s * 0.1).max(1.0);
            painter.circle_filled(Pos2::new(c.x + s * 0.32, c.y - s * 0.18), br, cut);
            painter.circle_filled(Pos2::new(c.x + s * 0.48, c.y + s * 0.02), br, cut);
        }
        UiIcon::Bookmark => {
            let pts = vec![
                Pos2::new(c.x - s * 0.46, c.y - s * 0.72),
                Pos2::new(c.x + s * 0.46, c.y - s * 0.72),
                Pos2::new(c.x + s * 0.46, c.y + s * 0.74),
                Pos2::new(c.x, c.y + s * 0.34),
                Pos2::new(c.x - s * 0.46, c.y + s * 0.74),
            ];
            painter.add(Shape::closed_line(pts, stroke));
        }
    }
}

pub fn paint_rounded_image(
    painter: &Painter,
    tex_id: TextureId,
    rect: Rect,
    rounding: Rounding,
    uv: Rect,
    tint: Color32,
) {
    let w = rect.width().max(1.0);
    let h = rect.height().max(1.0);
    let max_r = (w * 0.5).min(h * 0.5);
    let corners = [
        (rounding.nw.min(max_r), Pos2::new(rect.left() + rounding.nw.min(max_r), rect.top() + rounding.nw.min(max_r)), PI, PI * 1.5),
        (rounding.ne.min(max_r), Pos2::new(rect.right() - rounding.ne.min(max_r), rect.top() + rounding.ne.min(max_r)), PI * 1.5, TAU),
        (rounding.se.min(max_r), Pos2::new(rect.right() - rounding.se.min(max_r), rect.bottom() - rounding.se.min(max_r)), 0.0, FRAC_PI_2),
        (rounding.sw.min(max_r), Pos2::new(rect.left() + rounding.sw.min(max_r), rect.bottom() - rounding.sw.min(max_r)), FRAC_PI_2, PI),
    ];

    let mut perim: Vec<Pos2> = Vec::with_capacity(64);
    let segs = 14_usize;
    for (r, center, a0, a1) in corners {
        if r <= 0.5 {
            perim.push(center);
        } else {
            for i in 0..=segs {
                let ang = a0 + (a1 - a0) * (i as f32 / segs as f32);
                perim.push(Pos2::new(center.x + ang.cos() * r, center.y + ang.sin() * r));
            }
        }
    }

    let mut mesh = Mesh::with_texture(tex_id);
    let to_uv = |p: Pos2| -> Pos2 {
        let safe_w = w.max(1e-4);
        let safe_h = h.max(1e-4);
        Pos2::new(
            uv.left() + ((p.x - rect.left()) / safe_w) * uv.width(),
            uv.top() + ((p.y - rect.top()) / safe_h) * uv.height(),
        )
    };
    let push_v = |mesh: &mut Mesh, pos: Pos2| {
        mesh.vertices.push(egui::epaint::Vertex {
            pos,
            uv: to_uv(pos),
            color: tint,
        });
    };
    push_v(&mut mesh, rect.center());
    for &p in &perim {
        push_v(&mut mesh, p);
    }
    let n = perim.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + ((i + 1) % n));
    }
    painter.add(mesh);
}

pub fn paint_fluent_background_reveal(
    ctx: &egui::Context,
    accent_color: Color32,
    bg_tex: Option<&TextureHandle>,
    ambient_tint: Option<Color32>,
    brightness_pct: u32,
    reveal: Option<(Pos2, f32, Color32, Option<&TextureHandle>, u32)>,
) {
    let Some((origin, radius, old_accent, old_tex, old_bright)) = reveal else {
        paint_fluent_background(ctx, accent_color, bg_tex, ambient_tint, brightness_pct);
        return;
    };

    let rect = ctx.screen_rect();
    let painter = ctx.layer_painter(egui::LayerId::background()).with_clip_rect(rect);
    let segs = 64usize;
    let r = radius.max(1.0);

    let same_tex = match (old_tex, bg_tex) {
        (Some(a), Some(b)) => a.id() == b.id(),
        (None, None) => true,
        _ => false,
    };

    if same_tex && old_bright == brightness_pct && bg_tex.is_some() {
        paint_fluent_background(ctx, accent_color, bg_tex, ambient_tint, brightness_pct);
    } else {
        paint_fluent_background(ctx, old_accent, old_tex, None, old_bright);
        if let Some(tex) = bg_tex {
            let [tw, th] = tex.size();
            let tex_ar = (tw.max(1) as f32) / (th.max(1) as f32);
            let win_ar = (rect.width().max(1.0)) / (rect.height().max(1.0));
            let uv_rect = if tex_ar > win_ar {
                let half = (win_ar / tex_ar) * 0.5;
                Rect::from_min_max(Pos2::new(0.5 - half, 0.0), Pos2::new(0.5 + half, 1.0))
            } else {
                let half = (tex_ar / win_ar) * 0.5;
                Rect::from_min_max(Pos2::new(0.0, 0.5 - half), Pos2::new(1.0, 0.5 + half))
            };
            let b = ((brightness_pct.clamp(5, 100) as f32 / 100.0) * 255.0)
                .round()
                .clamp(12.0, 255.0) as u8;
            let b_lit = ((b as f32) * (1.0 - 42.0 / 255.0)).round().clamp(10.0, 255.0) as u8;
            let tint = Color32::from_rgb(b_lit, b_lit, b_lit);
            let to_uv = |p: Pos2| {
                let nx = (p.x - rect.left()) / rect.width().max(1.0);
                let ny = (p.y - rect.top()) / rect.height().max(1.0);
                Pos2::new(
                    uv_rect.left() + nx * uv_rect.width(),
                    uv_rect.top() + ny * uv_rect.height(),
                )
            };
            let mut mesh = Mesh::with_texture(tex.id());
            mesh.vertices.push(egui::epaint::Vertex {
                pos: origin,
                uv: to_uv(origin),
                color: tint,
            });
            for i in 0..=segs {
                let ang = (i as f32 / segs as f32) * TAU;
                let p = Pos2::new(origin.x + ang.cos() * r, origin.y + ang.sin() * r);
                mesh.vertices.push(egui::epaint::Vertex {
                    pos: p,
                    uv: to_uv(p),
                    color: tint,
                });
            }
            for i in 1..=segs {
                mesh.add_triangle(0, i as u32, (i + 1) as u32);
            }
            painter.add(mesh);
        } else {
            let base = Color32::from_rgb(12, 12, 14);
            let fill = Color32::from_rgb(
                (base.r() as u16 + (accent_color.r() as u16 / 10)) as u8,
                (base.g() as u16 + (accent_color.g() as u16 / 10)) as u8,
                (base.b() as u16 + (accent_color.b() as u16 / 9)) as u8,
            );
            let mut mesh = Mesh::default();
            mesh.colored_vertex(origin, fill);
            for i in 0..=segs {
                let ang = (i as f32 / segs as f32) * TAU;
                let p = Pos2::new(origin.x + ang.cos() * r, origin.y + ang.sin() * r);
                mesh.colored_vertex(p, fill);
            }
            for i in 1..=segs {
                mesh.add_triangle(0, i as u32, (i + 1) as u32);
            }
            painter.add(mesh);
        }
    }

    painter.circle_stroke(
        origin,
        r,
        Stroke::new(
            2.0_f32,
            Color32::from_rgba_unmultiplied(accent_color.r(), accent_color.g(), accent_color.b(), 125),
        ),
    );
}
