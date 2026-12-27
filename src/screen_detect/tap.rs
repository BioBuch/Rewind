use std::sync::Arc;

use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BOX, D3D11_CPU_ACCESS_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

use super::live::{CropKind, ScreenCrop, ScreenCropFeed};
use super::{
    even_crop, scale_region, valorant_kill_feed_rect, NormalizedRect, PixelRect,
    VALORANT_KILL_FEED, VALORANT_SCORE,
};

const FEED_EVERY_100NS: i64 = 2_000_000;
const SCORE_EVERY_100NS: i64 = 5_000_000;

struct Staging {
    texture: ID3D11Texture2D,
    rect: PixelRect,
    frame: (u32, u32),
}

struct TapRegion {
    kind: CropKind,
    area: NormalizedRect,
    every_100ns: i64,
    next_due_100ns: i64,
    staging: Option<Staging>,
    pending_100ns: Option<i64>,
}

impl TapRegion {
    fn new(kind: CropKind, area: NormalizedRect, every_100ns: i64) -> Self {
        Self {
            kind,
            area,
            every_100ns,
            next_due_100ns: 0,
            staging: None,
            pending_100ns: None,
        }
    }

    fn staging_for(&mut self, device: &ID3D11Device, frame: (u32, u32)) -> Option<&Staging> {
        if self.staging.as_ref().map(|s| s.frame) != Some(frame) {
            self.staging = None;
            let raw = match self.kind {
                CropKind::KillFeed => valorant_kill_feed_rect(frame.0, frame.1)?,
                CropKind::Score => scale_region(self.area, frame.0, frame.1)?,
            };
            let rect = even_crop(raw)?;
            let desc = D3D11_TEXTURE2D_DESC {
                Width: rect.w,
                Height: rect.h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut texture = None;
            unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture)) }.ok()?;
            self.staging = Some(Staging { texture: texture?, rect, frame });
        }
        self.staging.as_ref()
    }

    fn read_back(&self, context: &ID3D11DeviceContext, time_100ns: i64) -> Option<ScreenCrop> {
        let staging = self.staging.as_ref()?;
        let (width, height) = (staging.rect.w, staging.rect.h);
        let row_bytes = width as usize * 4;
        let mut bgra = Vec::with_capacity(row_bytes * height as usize);
        unsafe {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            context
                .Map(
                    &staging.texture,
                    0,
                    D3D11_MAP_READ,
                    D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                    Some(&mut mapped),
                )
                .ok()?;
            for y in 0..height as usize {
                let row = (mapped.pData as *const u8).add(y * mapped.RowPitch as usize);
                bgra.extend_from_slice(std::slice::from_raw_parts(row, row_bytes));
            }
            context.Unmap(&staging.texture, 0);
        }
        Some(ScreenCrop {
            kind: self.kind,
            bgra,
            width,
            height,
            frame_height: staging.frame.1,
            time_100ns,
        })
    }
}

pub struct ScreenTap {
    feed: Arc<ScreenCropFeed>,
    regions: [TapRegion; 2],
}

impl ScreenTap {
    pub fn new(feed: Arc<ScreenCropFeed>) -> Self {
        Self {
            feed,
            regions: [
                TapRegion::new(CropKind::KillFeed, VALORANT_KILL_FEED, FEED_EVERY_100NS),
                TapRegion::new(CropKind::Score, VALORANT_SCORE, SCORE_EVERY_100NS),
            ],
        }
    }

    pub fn sample(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        frame: &ID3D11Texture2D,
        now_100ns: i64,
    ) {
        if !self.feed.wanted() {
            return;
        }
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { frame.GetDesc(&mut desc) };
        if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            return;
        }
        for region in &mut self.regions {
            if region.pending_100ns.is_some() || now_100ns < region.next_due_100ns {
                continue;
            }
            let Some(staging) = region.staging_for(device, (desc.Width, desc.Height)) else {
                continue;
            };
            let rect = staging.rect;
            let area = D3D11_BOX {
                left: rect.x,
                top: rect.y,
                front: 0,
                right: rect.x + rect.w,
                bottom: rect.y + rect.h,
                back: 1,
            };
            unsafe {
                context.CopySubresourceRegion(
                    &staging.texture,
                    0,
                    0,
                    0,
                    0,
                    frame,
                    0,
                    Some(&area),
                );
            }
            region.pending_100ns = Some(now_100ns);
            region.next_due_100ns = now_100ns + region.every_100ns;
        }
    }

    pub fn collect(&mut self, context: &ID3D11DeviceContext) {
        for region in &mut self.regions {
            let Some(time_100ns) = region.pending_100ns else {
                continue;
            };
            if let Some(crop) = region.read_back(context, time_100ns) {
                region.pending_100ns = None;
                self.feed.push(crop);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
        D3D11_SUBRESOURCE_DATA, D3D11_USAGE_DEFAULT,
    };

    const W: u32 = 1920;
    const H: u32 = 1080;

    fn color_at(x: u32, y: u32) -> [u8; 4] {
        [x as u8, y as u8, (x >> 8) as u8 | ((y >> 8) as u8) << 4, 255]
    }

    fn device_and_frame() -> (ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D) {
        let pixels: Vec<u8> = (0..H).flat_map(|y| (0..W).flat_map(move |x| color_at(x, y))).collect();
        let desc = D3D11_TEXTURE2D_DESC {
            Width: W,
            Height: H,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: W * 4,
            SysMemSlicePitch: 0,
        };
        let (mut device, mut context, mut frame) = (None, None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .expect("software D3D11 device");
            let device: &ID3D11Device = device.as_ref().unwrap();
            device
                .CreateTexture2D(&desc, Some(&data), Some(&mut frame))
                .expect("frame texture");
        }
        (device.unwrap(), context.unwrap(), frame.unwrap())
    }

    fn collect_all(tap: &mut ScreenTap, context: &ID3D11DeviceContext) -> Vec<ScreenCrop> {
        unsafe { context.Flush() };
        let mut crops = Vec::new();
        for _ in 0..200 {
            tap.collect(context);
            crops.extend(std::iter::from_fn(|| tap.feed.pop()));
            if tap.regions.iter().all(|r| r.pending_100ns.is_none()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        crops
    }

    #[test]
    fn crops_hold_the_pixels_of_their_screen_area_at_their_own_rates() {
        let (device, context, frame) = device_and_frame();
        let feed = Arc::new(ScreenCropFeed::default());
        let mut tap = ScreenTap::new(feed.clone());

        tap.sample(&device, &context, &frame, 10_000_000);
        assert!(collect_all(&mut tap, &context).is_empty(), "not wanted yet");

        feed.set_wanted(true);
        tap.sample(&device, &context, &frame, 10_000_000);
        let crops = collect_all(&mut tap, &context);
        assert_eq!(crops.len(), 2);
        for (crop, (kind, x, y, w, h)) in crops.iter().zip([
            (CropKind::KillFeed, 1382, 54, 538, 378),
            (CropKind::Score, 691, 16, 536, 70),
        ]) {
            assert_eq!((crop.kind, crop.width, crop.height), (kind, w, h));
            assert_eq!((crop.frame_height, crop.time_100ns), (H, 10_000_000));
            assert_eq!(crop.bgra.len(), (w * h * 4) as usize);
            assert_eq!(crop.bgra[..4], color_at(x, y));
            assert_eq!(crop.bgra[crop.bgra.len() - 4..], color_at(x + w - 1, y + h - 1));
        }

        tap.sample(&device, &context, &frame, 11_000_000);
        assert!(collect_all(&mut tap, &context).is_empty(), "nothing due");
        tap.sample(&device, &context, &frame, 12_000_000);
        let kinds: Vec<_> = collect_all(&mut tap, &context).iter().map(|c| c.kind).collect();
        assert_eq!(kinds, [CropKind::KillFeed]);
    }
}
