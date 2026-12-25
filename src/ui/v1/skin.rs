use super::*;

pub struct Skin {
    pub canvas: Color32,
    pub surface_1: Color32,
    pub surface_2: Color32,
    pub surface_3: Color32,
    pub track: Color32,
    pub hairline: Color32,
    pub ink: Color32,
    pub ink_muted: Color32,
    pub success: Color32,
    pub danger: Color32,
    pub recorder_off: Color32,
    pub pressed: Color32,
    pub open: Color32,
}

const REWIND: Skin = Skin {
    canvas: CANVAS,
    surface_1: SURFACE_1,
    surface_2: SURFACE_2,
    surface_3: SURFACE_3,
    track: SURFACE_3,
    hairline: HAIRLINE,
    ink: INK,
    ink_muted: INK_MUTED,
    success: Color32::from_rgb(0x22, 0xC5, 0x5E),
    danger: Color32::from_rgb(0xF4, 0x36, 0x30),
    recorder_off: Color32::from_rgb(0xFF, 0x7A, 0x3D),
    pressed: Color32::from_rgba_premultiplied(41, 41, 41, 41),
    open: Color32::from_rgba_premultiplied(31, 31, 31, 31),
};

const REFRESH: Skin = Skin {
    canvas: Color32::from_rgb(0x12, 0x12, 0x12),
    surface_1: Color32::from_rgb(0x1B, 0x1B, 0x1B),
    surface_2: Color32::from_rgb(0x28, 0x28, 0x28),
    surface_3: Color32::from_rgb(0x28, 0x28, 0x28),
    track: Color32::from_rgb(0x38, 0x38, 0x38),
    hairline: Color32::from_rgba_premultiplied(18, 18, 18, 18),
    ink: Color32::from_rgb(0xF7, 0xF7, 0xF7),
    ink_muted: Color32::from_rgb(0xA6, 0xA6, 0xA6),
    success: Color32::from_rgb(0x34, 0xD3, 0x99),
    danger: Color32::from_rgb(0xFF, 0x54, 0x4D),
    recorder_off: Color32::from_rgb(0xFF, 0x7A, 0x3D),
    pressed: Color32::from_rgba_premultiplied(36, 36, 36, 36),
    open: Color32::from_rgba_premultiplied(36, 36, 36, 36),
};

pub const SHELL: Color32 = Color32::from_rgb(0x0A, 0x0A, 0x0A);
pub const INK_DIM: Color32 = Color32::from_rgb(0x94, 0x94, 0x94);
pub const GOLD: Color32 = Color32::from_rgb(0xFA, 0xCC, 0x15);
pub const DANGER_FILL: Color32 = Color32::from_rgb(0xD9, 0x25, 0x20);
pub const DANGER_SOFT: Color32 = Color32::from_rgba_premultiplied(43, 9, 8, 46);

const MOST_SEE_THROUGH: f32 = 0.72;
const BRIGHTEST_CARD: f32 = 48.0;

thread_local! {
    static GLASS: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
}

pub fn refresh() -> bool {
    ui_theme() == UiTheme::RewindRefresh
}

pub fn pick<T>(rewind: T, refreshed: T) -> T {
    if refresh() {
        refreshed
    } else {
        rewind
    }
}

fn skin() -> &'static Skin {
    pick(&REWIND, &REFRESH)
}

pub fn canvas() -> Color32 {
    skin().canvas
}

pub fn surface_1() -> Color32 {
    skin().surface_1
}

pub fn surface_2() -> Color32 {
    skin().surface_2
}

pub fn surface_3() -> Color32 {
    skin().surface_3
}

pub fn track() -> Color32 {
    skin().track
}

pub fn hairline() -> Color32 {
    skin().hairline
}

pub fn ink() -> Color32 {
    skin().ink
}

pub fn ink_muted() -> Color32 {
    skin().ink_muted
}

pub fn success() -> Color32 {
    skin().success
}

pub fn danger() -> Color32 {
    skin().danger
}

pub fn recorder_off() -> Color32 {
    skin().recorder_off
}

pub fn pressed() -> Color32 {
    skin().pressed
}

pub fn open_fill() -> Color32 {
    skin().open
}

pub fn set_see_through(brightness_pct: Option<u32>) {
    GLASS.with(|g| g.set(brightness_pct.map_or(1.0, |b| glass_alpha(surface_1(), b))));
}

fn glass_alpha(card: Color32, brightness_pct: u32) -> f32 {
    let card = card.r() as f32;
    let behind = brightness_pct as f32 * 2.55;
    (1.0 - (BRIGHTEST_CARD - card) / (behind - card).max(1.0)).clamp(MOST_SEE_THROUGH, 1.0)
}

pub fn see_through() -> bool {
    GLASS.with(|g| g.get()) < 1.0
}

pub fn glass(fill: Color32) -> Color32 {
    fill.gamma_multiply(GLASS.with(|g| g.get()))
}

pub fn on_card(fill: Color32) -> Color32 {
    if !see_through() {
        return fill;
    }
    let card = surface_1().r() as f32;
    let lift = ((fill.r() as f32 - card) / (1.0 - card / 255.0)).round().max(0.0) as u8;
    Color32::from_rgba_premultiplied(lift, lift, lift, lift)
}

pub fn button_round(height: f32) -> f32 {
    pick(height * 0.5, if height > 33.0 { 12.0 } else { 9.0 })
}

pub fn selected_fill() -> Color32 {
    pick(accent().active, ink())
}

pub fn selected_text() -> Color32 {
    pick(ink(), SHELL)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Color32, b: Color32) -> f32 {
        let lum = |c: Color32| {
            let part = |v: u8| {
                let v = v as f32 / 255.0;
                if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * part(c.r()) + 0.7152 * part(c.g()) + 0.0722 * part(c.b())
        };
        let (a, b) = (lum(a), lum(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_is_readable_on_every_surface_of_both_looks() {
        for skin in [&REWIND, &REFRESH] {
            for surface in [skin.canvas, skin.surface_1, skin.surface_2, skin.surface_3] {
                assert!(contrast(skin.ink, surface) >= 4.5);
                assert!(contrast(skin.ink_muted, surface) >= 4.5, "{:?}", surface);
                assert!(contrast(skin.success, surface) >= 4.5);
            }
        }
        assert!(contrast(REFRESH.danger, REFRESH.surface_1) >= 4.5);
        assert!(contrast(Color32::WHITE, DANGER_FILL) >= 4.5);
    }

    #[test]
    fn a_see_through_card_shows_the_picture_and_keeps_text_readable() {
        for (theme, skin) in [(UiTheme::Rewind, &REWIND), (UiTheme::RewindRefresh, &REFRESH)] {
            UI_THEME.with(|t| t.set(theme));
            for brightness in 5..=100 {
                set_see_through(Some(brightness));
                assert!(see_through());
                let white = Color32::from_gray((brightness as f32 * 2.55).round() as u8);
                let card = widgets::over(white, glass(surface_1()), 1.0);
                let dark = widgets::over(Color32::BLACK, glass(surface_1()), 1.0);
                assert!(card.r() >= dark.r() + 3, "{brightness}: the picture is gone");
                assert!(contrast(skin.ink, card) >= 7.0);
                assert!(contrast(skin.ink_muted, card) >= 4.5, "{brightness}: {card:?}");
            }
            for solid in [surface_2(), surface_3(), track()] {
                let seen = widgets::over(surface_1(), on_card(solid), 1.0);
                assert!(seen.r().abs_diff(solid.r()) <= 1 && seen.a() == 255);
            }
            set_see_through(None);
            assert!(!see_through());
            assert_eq!((glass(surface_1()), on_card(track())), (surface_1(), track()));
        }
        UI_THEME.with(|t| t.set(UiTheme::Rewind));
    }

    #[test]
    fn the_rewind_look_keeps_its_own_colors() {
        UI_THEME.with(|t| t.set(UiTheme::Rewind));
        assert_eq!((canvas(), surface_1(), ink()), (CANVAS, SURFACE_1, INK));
        assert_eq!(button_round(40.0), 20.0);
        UI_THEME.with(|t| t.set(UiTheme::RewindRefresh));
        assert_ne!(canvas(), CANVAS);
        assert_eq!((button_round(30.0), button_round(38.0)), (9.0, 12.0));
        UI_THEME.with(|t| t.set(UiTheme::Rewind));
    }
}
