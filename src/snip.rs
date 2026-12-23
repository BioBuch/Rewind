use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ColorType, ImageEncoder};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnipRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl SnipRect {
    pub fn from_points(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        let min_x = x0.min(x1);
        let min_y = y0.min(y1);
        let max_x = x0.max(x1);
        let max_y = y0.max(y1);
        Self {
            x: min_x,
            y: min_y,
            w: (max_x - min_x).max(0),
            h: (max_y - min_y).max(0),
        }
    }

    pub fn clamp_to(self, bounds: SnipRect) -> Self {
        let left = self.x.max(bounds.x);
        let top = self.y.max(bounds.y);
        let right = (self.x + self.w).min(bounds.x + bounds.w);
        let bottom = (self.y + self.h).min(bounds.y + bounds.h);
        Self {
            x: left,
            y: top,
            w: (right - left).max(0),
            h: (bottom - top).max(0),
        }
    }

    pub fn contains(self, px: i32, py: i32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }

    pub fn is_valid(self) -> bool {
        self.w >= 2 && self.h >= 2
    }
}

/// Crops a 1:1 lossless BGRA region from a top-down virtual-desktop buffer.
/// Forces alpha to 255 so GDI BitBlt desktop capture never writes transparent pixels.
pub fn crop_bgra_lossless(
    src_w: u32,
    src_h: u32,
    src_bgra: &[u8],
    rect: SnipRect,
) -> Option<(u32, u32, Vec<u8>)> {
    let clamped = rect.clamp_to(SnipRect {
        x: 0,
        y: 0,
        w: src_w as i32,
        h: src_h as i32,
    });
    if clamped.w <= 0 || clamped.h <= 0 {
        return None;
    }
    let expected_src_len = (src_w as usize)
        .checked_mul(src_h as usize)?
        .checked_mul(4)?;
    if src_bgra.len() < expected_src_len {
        return None;
    }

    let cw = clamped.w as u32;
    let ch = clamped.h as u32;
    let sx = clamped.x as usize;
    let sy = clamped.y as usize;
    let row_bytes = (cw as usize) * 4;
    let src_stride = (src_w as usize) * 4;
    let mut out = vec![0_u8; row_bytes * (ch as usize)];

    for row in 0..(ch as usize) {
        let src_off = (sy + row) * src_stride + sx * 4;
        let dst_off = row * row_bytes;
        let src_slice = &src_bgra[src_off..src_off + row_bytes];
        let dst_slice = &mut out[dst_off..dst_off + row_bytes];
        dst_slice.copy_from_slice(src_slice);
        for px in dst_slice.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
    }

    Some((cw, ch, out))
}

/// Encodes a top-down BGRA buffer as a 100% lossless 24-bit/32-bit PNG.
pub fn encode_bgra_to_png_lossless(width: u32, height: u32, bgra: &[u8]) -> Result<Vec<u8>, String> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "Image dimensions overflow".to_owned())?;
    if bgra.len() < expected {
        return Err("BGRA buffer shorter than image dimensions".to_owned());
    }

    let mut rgba = Vec::with_capacity(expected);
    for px in bgra[..expected].as_chunks::<4>().0 {
        rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
    }

    let mut out = Vec::new();
    let encoder = PngEncoder::new_with_quality(
        Cursor::new(&mut out),
        CompressionType::Fast,
        FilterType::Adaptive,
    );
    encoder
        .write_image(&rgba, width, height, ColorType::Rgba8.into())
        .map_err(|e| format!("PNG encode failed: {e}"))?;
    Ok(out)
}

/// Converts a top-down 32-bit BGRA image into a bottom-up `CF_DIB` payload
/// (`BITMAPINFOHEADER` + bottom-up BGRA pixels) for Windows clipboard compatibility.
pub fn bgra_to_dib_bytes(width: u32, height: u32, bgra: &[u8]) -> Vec<u8> {
    let row_bytes = (width as usize) * 4;
    let pixel_bytes = row_bytes.saturating_mul(height as usize);
    if width == 0 || height == 0 || bgra.len() < pixel_bytes {
        return Vec::new();
    }

    let header_size = 40_usize;
    let mut out = Vec::with_capacity(header_size + pixel_bytes);

    // BITMAPINFOHEADER (40 bytes, little-endian)
    out.extend_from_slice(&(header_size as u32).to_le_bytes()); // biSize
    out.extend_from_slice(&(width as i32).to_le_bytes()); // biWidth
    out.extend_from_slice(&(height as i32).to_le_bytes()); // biHeight (+ = bottom-up)
    out.extend_from_slice(&1_u16.to_le_bytes()); // biPlanes
    out.extend_from_slice(&32_u16.to_le_bytes()); // biBitCount
    out.extend_from_slice(&0_u32.to_le_bytes()); // biCompression (BI_RGB)
    out.extend_from_slice(&(pixel_bytes as u32).to_le_bytes()); // biSizeImage
    out.extend_from_slice(&0_i32.to_le_bytes()); // biXPelsPerMeter
    out.extend_from_slice(&0_i32.to_le_bytes()); // biYPelsPerMeter
    out.extend_from_slice(&0_u32.to_le_bytes()); // biClrUsed
    out.extend_from_slice(&0_u32.to_le_bytes()); // biClrImportant

    for row in (0..height as usize).rev() {
        let off = row * row_bytes;
        out.extend_from_slice(&bgra[off..off + row_bytes]);
    }
    out
}

/// Applies deterministic block pixelation in-place for privacy/blur annotations.
pub fn pixelate_region_bgra(
    img_w: u32,
    img_h: u32,
    bgra: &mut [u8],
    rect: SnipRect,
    block_size: u32,
) {
    let clamped = rect.clamp_to(SnipRect {
        x: 0,
        y: 0,
        w: img_w as i32,
        h: img_h as i32,
    });
    if clamped.w <= 0 || clamped.h <= 0 || block_size == 0 {
        return;
    }
    let bs = block_size.max(4) as i32;
    let stride = (img_w as usize) * 4;
    if bgra.len() < stride * (img_h as usize) {
        return;
    }

    let mut by = clamped.y;
    while by < clamped.y + clamped.h {
        let bh = bs.min(clamped.y + clamped.h - by);
        let mut bx = clamped.x;
        while bx < clamped.x + clamped.w {
            let bw = bs.min(clamped.x + clamped.w - bx);
            let mut sum_b = 0_u64;
            let mut sum_g = 0_u64;
            let mut sum_r = 0_u64;
            let mut count = 0_u64;
            for y in by..(by + bh) {
                for x in bx..(bx + bw) {
                    let off = (y as usize) * stride + (x as usize) * 4;
                    sum_b += bgra[off] as u64;
                    sum_g += bgra[off + 1] as u64;
                    sum_r += bgra[off + 2] as u64;
                    count += 1;
                }
            }
            if let (Some(avg_b), Some(avg_g), Some(avg_r)) = (
                sum_b.checked_div(count),
                sum_g.checked_div(count),
                sum_r.checked_div(count),
            ) {
                let avg_b = avg_b as u8;
                let avg_g = avg_g as u8;
                let avg_r = avg_r as u8;
                for y in by..(by + bh) {
                    for x in bx..(bx + bw) {
                        let off = (y as usize) * stride + (x as usize) * 4;
                        bgra[off] = avg_b;
                        bgra[off + 1] = avg_g;
                        bgra[off + 2] = avg_r;
                        bgra[off + 3] = 255;
                    }
                }
            }
            bx += bs;
        }
        by += bs;
    }
}

pub fn save_lossless_png(folder: &Path, width: u32, height: u32, bgra: &[u8]) -> Result<PathBuf, String> {
    std::fs::create_dir_all(folder).map_err(|e| format!("Failed to create screenshots dir: {e}"))?;
    let png_bytes = encode_bgra_to_png_lossless(width, height, bgra)?;
    let ts = crate::win_ffi::unix_now_secs();
    let mut candidate = folder.join(format!("Rewind_Snip_{ts}.png"));
    let mut idx = 1_u32;
    while candidate.exists() {
        candidate = folder.join(format!("Rewind_Snip_{ts}_{idx}.png"));
        idx += 1;
    }
    std::fs::write(&candidate, &png_bytes)
        .map_err(|e| format!("Failed to write screenshot: {e}"))?;
    Ok(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_and_lossless_png_roundtrip_exact_pixels() {
        // 4x4 BGRA image where pixel (x, y) has B=x*40, G=y*50, R=120, A=0 (simulating BitBlt alpha=0)
        let mut src = vec![0_u8; 4 * 4 * 4];
        for y in 0..4_u32 {
            for x in 0..4_u32 {
                let off = ((y * 4 + x) * 4) as usize;
                src[off] = (x * 40) as u8;
                src[off + 1] = (y * 50) as u8;
                src[off + 2] = 120;
                src[off + 3] = 0;
            }
        }

        let (cw, ch, cropped) =
            crop_bgra_lossless(4, 4, &src, SnipRect::from_points(1, 2, 3, 4)).expect("crop");
        assert_eq!((cw, ch), (2, 2));
        // Top-left of crop is (1, 2): B=40, G=100, R=120, A=255
        assert_eq!(&cropped[0..4], &[40, 100, 120, 255]);

        let png = encode_bgra_to_png_lossless(cw, ch, &cropped).expect("png");
        let decoded = image::load_from_memory(&png).expect("decode").to_rgba8();
        assert_eq!(decoded.dimensions(), (2, 2));
        assert_eq!(decoded.get_pixel(0, 0).0, [120, 100, 40, 255]);
        assert_eq!(decoded.get_pixel(1, 1).0, [120, 150, 80, 255]);
    }

    #[test]
    fn dib_conversion_flips_rows_bottom_up() {
        let top_down = vec![
            1, 2, 3, 255, // row 0
            9, 8, 7, 255, // row 1
        ];
        let dib = bgra_to_dib_bytes(1, 2, &top_down);
        assert_eq!(dib.len(), 40 + 8);
        assert_eq!(&dib[40..44], &[9, 8, 7, 255]);
        assert_eq!(&dib[44..48], &[1, 2, 3, 255]);
    }

    #[test]
    fn pixelate_region_averages_block() {
        let mut img = vec![0_u8; 4 * 4 * 4];
        for px in img.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[10, 20, 30, 255]);
        }
        img[0] = 50; // (0,0) B=50
        pixelate_region_bgra(4, 4, &mut img, SnipRect { x: 0, y: 0, w: 4, h: 4 }, 4);
        // Average B = (50 + 15*10) / 16 = 200/16 = 12
        assert_eq!(img[0], 12);
        assert_eq!(img[4], 12);
        assert_eq!(img[1], 20);
        assert_eq!(img[2], 30);
    }
}
