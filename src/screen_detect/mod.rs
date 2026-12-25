pub mod live;
pub mod score;
pub mod tap;
pub mod valorant;
pub mod video;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NormalizedRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

pub const VALORANT_KILL_FEED: NormalizedRect = NormalizedRect {
    x: 0.72,
    y: 0.05,
    w: 0.28,
    h: 0.35,
};

pub const VALORANT_SCORE: NormalizedRect = NormalizedRect {
    x: 0.36,
    y: 0.015,
    w: 0.28,
    h: 0.065,
};

pub fn scale_region(rect: NormalizedRect, frame_w: u32, frame_h: u32) -> Option<PixelRect> {
    if frame_w < 2 || frame_h < 2 || rect.w <= 0.0 || rect.h <= 0.0 {
        return None;
    }
    let x0 = (rect.x.max(0.0) * frame_w as f32).floor() as u32;
    let y0 = (rect.y.max(0.0) * frame_h as f32).floor() as u32;
    let x1 = ((rect.x + rect.w).min(1.0) * frame_w as f32).floor() as u32;
    let y1 = ((rect.y + rect.h).min(1.0) * frame_h as f32).floor() as u32;
    if x1 > x0 && y1 > y0 {
        Some(PixelRect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        })
    } else {
        None
    }
}

pub fn even_crop(rect: PixelRect) -> Option<PixelRect> {
    let w = rect.w & !1;
    let h = rect.h & !1;
    if w == 0 || h == 0 {
        None
    } else {
        Some(PixelRect { w, h, ..rect })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_region_clamps_and_rejects_invalid() {
        let rect = NormalizedRect {
            x: 0.5,
            y: 0.5,
            w: 0.2,
            h: 0.2,
        };
        assert_eq!(
            scale_region(rect, 1920, 1080),
            Some(PixelRect {
                x: 960,
                y: 540,
                w: 384,
                h: 216
            })
        );
        let bad = NormalizedRect {
            x: 1.0,
            y: 1.0,
            w: 0.2,
            h: 0.2,
        };
        assert_eq!(scale_region(bad, 1920, 1080), None);
        let negative = NormalizedRect {
            x: 0.2,
            y: 0.2,
            w: -0.1,
            h: 0.1,
        };
        assert_eq!(scale_region(negative, 1920, 1080), None);
        assert_eq!(scale_region(rect, 0, 0), None);
    }

    #[test]
    fn valorant_regions_are_even_crops_at_1080p() {
        let feed = scale_region(VALORANT_KILL_FEED, 1920, 1080).unwrap();
        let score = scale_region(VALORANT_SCORE, 1920, 1080).unwrap();
        assert_eq!(feed, PixelRect { x: 1382, y: 54, w: 538, h: 378 });
        assert_eq!(score, PixelRect { x: 691, y: 16, w: 537, h: 70 });
        assert_eq!(even_crop(score), Some(PixelRect { x: 691, y: 16, w: 536, h: 70 }));
        assert_eq!(even_crop(PixelRect { x: 0, y: 0, w: 1, h: 2 }), None);
    }
}
