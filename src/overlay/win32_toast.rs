use std::cell::RefCell;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::Instant;

use crate::config::{OverlayConfig, OverlayPosition};
use crate::overlay::{OverlayCommand, WM_APP_OVERLAY_CMD};
use crate::win_ffi::{to_wide_null, TimerPeriodGuard};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW,
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, SelectObject, SetBkMode, SetTextColor,
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    BLENDFUNCTION, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER,
    HDC, HFONT, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTOPRIMARY, MONITOR_DEFAULTTONEAREST,
    TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
    GetMessageW, KillTimer, PostQuitMessage, RegisterClassExW, SetTimer,
    SetWindowDisplayAffinity, ShowWindow, TranslateMessage, UpdateLayeredWindow, HCURSOR, HICON,
    MSG, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_POPUP,
};

const TIMER_ANIM: usize = 1;
const TIMER_HIDE: usize = 2;
const FADE_IN_MS: f32 = 220.0;
const FADE_OUT_MS: f32 = 180.0;
const ANIM_TICK_MS: u32 = 8;
const LOGICAL_TOAST_W: i32 = 308;
const LOGICAL_TOAST_H: i32 = 68;
const LOGICAL_MEDAL_W: i32 = 236;
const LOGICAL_MEDAL_H: i32 = 46;
const LOGICAL_SHADOW_PAD: i32 = 10;
const LOGICAL_MARGIN: i32 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AnimPhase {
    Hidden,
    FadeIn,
    Hold,
    FadeOut,
}

struct RaiiDib {
    dc: HDC,
    bmp: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
    bar_x0: i32,
    bar_x1: i32,
    bar_y0: i32,
    bar_y1: i32,
    accent_rgb: [u8; 3],
}

impl RaiiDib {
    fn new(w: i32, h: i32) -> Option<(Self, *mut u8)> {
        unsafe {
            let dc = CreateCompatibleDC(HDC::default());
            if dc.0.is_null() {
                return None;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down premultiplied BGRA
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut std::ffi::c_void = null_mut();
            let Ok(bmp) = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(dc);
                return None;
            };
            let _ = SelectObject(dc, HGDIOBJ(bmp.0));
            let ptr = bits as *mut u8;
            Some((
                Self {
                    dc,
                    bmp: HGDIOBJ(bmp.0),
                    bits: ptr,
                    w,
                    h,
                    bar_x0: 0,
                    bar_x1: 0,
                    bar_y0: 0,
                    bar_y1: 0,
                    accent_rgb: [52, 211, 153],
                },
                ptr,
            ))
        }
    }

    /// Updates only the ~2px-tall countdown bar strip in-place (<2 us, zero allocations).
    fn update_countdown_bar(&self, fraction: f32) {
        if self.bits.is_null() || self.bar_x1 <= self.bar_x0 || self.bar_y1 <= self.bar_y0 {
            return;
        }
        let f = fraction.clamp(0.0, 1.0);
        let fill_end = self.bar_x0 + (((self.bar_x1 - self.bar_x0) as f32) * f).round() as i32;
        let len = (self.w as usize) * (self.h as usize) * 4;
        let buf = unsafe { std::slice::from_raw_parts_mut(self.bits, len) };

        let ar = (16.0 + (self.accent_rgb[0] as f32 - 16.0) * 0.78).round() as u8;
        let ag = (16.0 + (self.accent_rgb[1] as f32 - 16.0) * 0.78).round() as u8;
        let ab = (20.0 + (self.accent_rgb[2] as f32 - 20.0) * 0.78).round() as u8;
        let active_px = [ab, ag, ar, 255];
        let track_px = [32_u8, 28, 28, 255];

        for y in self.bar_y0..self.bar_y1 {
            let row = (y as usize) * (self.w as usize) * 4;
            for x in self.bar_x0..self.bar_x1 {
                let off = row + (x as usize) * 4;
                if x < fill_end {
                    buf[off..off + 4].copy_from_slice(&active_px);
                } else {
                    buf[off..off + 4].copy_from_slice(&track_px);
                }
            }
        }
    }
}

impl Drop for RaiiDib {
    fn drop(&mut self) {
        unsafe {
            if !self.bmp.0.is_null() {
                let _ = DeleteObject(self.bmp);
            }
            if !self.dc.0.is_null() {
                let _ = DeleteDC(self.dc);
            }
        }
    }
}

struct OverlayState {
    config: OverlayConfig,
    rx: Receiver<OverlayCommand>,
    dib: Option<RaiiDib>,
    base_rect: RECT,
    phase: AnimPhase,
    anim_start: Instant,
    hold_start: Instant,
    title_font: HFONT,
    sub_font: HFONT,
    last_dpi: u32,
    timer_1ms: Option<TimerPeriodGuard>,
}

impl OverlayState {
    fn new(config: OverlayConfig, rx: Receiver<OverlayCommand>) -> Self {
        let (title_font, sub_font) = create_toast_fonts(96);
        Self {
            config,
            rx,
            dib: None,
            base_rect: RECT::default(),
            phase: AnimPhase::Hidden,
            anim_start: Instant::now(),
            hold_start: Instant::now(),
            title_font,
            sub_font,
            last_dpi: 96,
            timer_1ms: None,
        }
    }

    fn ensure_fonts_for_dpi(&mut self, dpi: u32) {
        if self.last_dpi == dpi {
            return;
        }
        unsafe {
            if !self.title_font.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(self.title_font.0));
            }
            if !self.sub_font.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(self.sub_font.0));
            }
        }
        let (tf, sf) = create_toast_fonts(dpi);
        self.title_font = tf;
        self.sub_font = sf;
        self.last_dpi = dpi;
    }

    fn drain_commands(&mut self, hwnd: HWND) {
        while let Ok(cmd) = self.rx.try_recv() {
            match cmd {
                OverlayCommand::UpdateConfig(new_cfg) => {
                    let excl_changed =
                        self.config.exclude_from_capture != new_cfg.exclude_from_capture;
                    self.config = new_cfg.normalized();
                    if excl_changed {
                        apply_capture_exclusion(hwnd, self.config.exclude_from_capture);
                    }
                    if self.config.mode != crate::config::OverlayMode::CustomOverlay {
                        self.hide_now(hwnd);
                    }
                }
                OverlayCommand::Show {
                    title,
                    subtitle,
                    accent_rgb,
                } => {
                    self.show_toast(hwnd, &title, subtitle.as_deref(), accent_rgb);
                }
            }
        }
    }

    fn show_toast(
        &mut self,
        hwnd: HWND,
        title: &str,
        subtitle: Option<&str>,
        accent_rgb: [u8; 3],
    ) {
        let (work_rect, dpi) = active_monitor_work_area_and_dpi();
        self.ensure_fonts_for_dpi(dpi);
        let scale = dpi as f32 / 96.0;
        let pad = (LOGICAL_SHADOW_PAD as f32 * scale).round() as i32;
        let margin = (LOGICAL_MARGIN as f32 * scale).round() as i32;
        let (card_w, card_h) = if self.config.medal_style {
            (
                (LOGICAL_MEDAL_W as f32 * scale).round() as i32,
                (LOGICAL_MEDAL_H as f32 * scale).round() as i32,
            )
        } else {
            (
                (LOGICAL_TOAST_W as f32 * scale).round() as i32,
                (LOGICAL_TOAST_H as f32 * scale).round() as i32,
            )
        };
        let card_rect = compute_toast_rect(work_rect, card_w, card_h, margin, self.config.position);
        self.base_rect = RECT {
            left: card_rect.left - pad,
            top: card_rect.top - pad,
            right: card_rect.right + pad,
            bottom: card_rect.bottom + pad,
        };

        let new_dib = if self.config.medal_style {
            render_medal_pill_dib(card_w, card_h, pad, scale, title, self.title_font)
        } else {
            render_toast_dib(
                card_w,
                card_h,
                pad,
                scale,
                title,
                subtitle,
                accent_rgb,
                self.title_font,
                self.sub_font,
            )
        };
        let Some(new_dib) = new_dib else {
            return;
        };
        self.dib = Some(new_dib);

        unsafe {
            let _ = KillTimer(hwnd, TIMER_ANIM);
            let _ = KillTimer(hwnd, TIMER_HIDE);
        }

        if self.config.animate_fade {
            self.phase = AnimPhase::FadeIn;
            self.anim_start = Instant::now();
            self.timer_1ms = Some(TimerPeriodGuard::acquire_1ms());
            self.push_layered_frame(hwnd, 0.0, 0.0);
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let _ = SetTimer(hwnd, TIMER_ANIM, ANIM_TICK_MS, None);
            }
        } else {
            self.phase = AnimPhase::Hold;
            self.hold_start = Instant::now();
            self.timer_1ms = None;
            self.push_layered_frame(hwnd, 1.0, 1.0);
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let _ = SetTimer(hwnd, TIMER_HIDE, self.config.duration_ms, None);
            }
        }
    }

    fn on_timer(&mut self, hwnd: HWND, timer_id: usize) {
        if timer_id == TIMER_HIDE {
            unsafe {
                let _ = KillTimer(hwnd, TIMER_HIDE);
            }
            if self.config.animate_fade {
                if let Some(dib) = &self.dib {
                    dib.update_countdown_bar(0.0);
                }
                self.phase = AnimPhase::FadeOut;
                self.anim_start = Instant::now();
                self.timer_1ms = Some(TimerPeriodGuard::acquire_1ms());
                unsafe {
                    let _ = SetTimer(hwnd, TIMER_ANIM, ANIM_TICK_MS, None);
                }
            } else {
                self.hide_now(hwnd);
            }
            return;
        }

        if timer_id == TIMER_ANIM {
            match self.phase {
                AnimPhase::FadeIn => {
                    let elapsed_ms = self.anim_start.elapsed().as_secs_f32() * 1000.0;
                    let t = (elapsed_ms / FADE_IN_MS).clamp(0.0, 1.0);
                    let alpha_ease = 1.0 - (1.0 - t).powi(3);
                    let slide_ease = 1.0 - (1.0 - t).powi(5);
                    self.push_layered_frame(hwnd, alpha_ease, slide_ease);
                    if t >= 1.0 {
                        self.phase = AnimPhase::Hold;
                        self.hold_start = Instant::now();
                        self.timer_1ms = None;
                        unsafe {
                            let _ = KillTimer(hwnd, TIMER_ANIM);
                            let _ = SetTimer(hwnd, TIMER_HIDE, self.config.duration_ms, None);
                            if !self.config.medal_style {
                                let _ = SetTimer(hwnd, TIMER_ANIM, 33, None);
                            }
                        }
                    }
                }
                AnimPhase::Hold => {
                    if let Some(dib) = &self.dib {
                        let elapsed = self.hold_start.elapsed().as_secs_f32() * 1000.0;
                        let rem = 1.0 - (elapsed / (self.config.duration_ms as f32).max(1.0));
                        dib.update_countdown_bar(rem);
                    }
                    self.push_layered_frame(hwnd, 1.0, 1.0);
                }
                AnimPhase::FadeOut => {
                    let elapsed_ms = self.anim_start.elapsed().as_secs_f32() * 1000.0;
                    let t = (elapsed_ms / FADE_OUT_MS).clamp(0.0, 1.0);
                    let ease = (1.0 - t).powi(3);
                    self.push_layered_frame(hwnd, ease, ease);
                    if t >= 1.0 {
                        self.hide_now(hwnd);
                    }
                }
                AnimPhase::Hidden => unsafe {
                    self.timer_1ms = None;
                    let _ = KillTimer(hwnd, TIMER_ANIM);
                },
            }
        }
    }

    fn push_layered_frame(&self, hwnd: HWND, alpha_progress: f32, slide_progress: f32) {
        let Some(dib) = &self.dib else {
            return;
        };
        let alpha = ((self.config.opacity as f32) * alpha_progress.clamp(0.0, 1.0))
            .round()
            .clamp(0.0, 255.0) as u8;
        let (dx, dy) = if self.config.medal_style {
            let max_drop = if self.phase == AnimPhase::FadeOut {
                14.0_f32
            } else {
                28.0_f32
            };
            let v_dir = match self.config.position {
                OverlayPosition::TopLeft | OverlayPosition::TopRight => -1.0_f32,
                OverlayPosition::BottomLeft | OverlayPosition::BottomRight => 1.0_f32,
            };
            (0, ((1.0 - slide_progress) * max_drop * v_dir).round() as i32)
        } else {
            let slide_dir = match self.config.position {
                OverlayPosition::TopLeft | OverlayPosition::BottomLeft => -1.0_f32,
                OverlayPosition::TopRight | OverlayPosition::BottomRight => 1.0_f32,
            };
            let max_slide = if self.phase == AnimPhase::FadeOut {
                8.0_f32
            } else {
                18.0_f32
            };
            (((1.0 - slide_progress) * max_slide * slide_dir).round() as i32, 0)
        };

        let dst_pt = POINT {
            x: self.base_rect.left + dx,
            y: self.base_rect.top + dy,
        };
        let size = SIZE {
            cx: dib.w,
            cy: dib.h,
        };
        let src_pt = POINT { x: 0, y: 0 };
        let bf = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            let _ = UpdateLayeredWindow(
                hwnd,
                HDC::default(),
                Some(&dst_pt),
                Some(&size),
                dib.dc,
                Some(&src_pt),
                COLORREF(0),
                Some(&bf),
                ULW_ALPHA,
            );
        }
    }

    fn hide_now(&mut self, hwnd: HWND) {
        self.phase = AnimPhase::Hidden;
        self.timer_1ms = None;
        unsafe {
            let _ = KillTimer(hwnd, TIMER_ANIM);
            let _ = KillTimer(hwnd, TIMER_HIDE);
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

impl Drop for OverlayState {
    fn drop(&mut self) {
        unsafe {
            if !self.title_font.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(self.title_font.0));
            }
            if !self.sub_font.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(self.sub_font.0));
            }
        }
    }
}

thread_local! {
    static STATE_CELL: RefCell<Option<OverlayState>> = const { RefCell::new(None) };
}

pub(crate) fn run_overlay_thread(
    config: OverlayConfig,
    rx: Receiver<OverlayCommand>,
    hwnd_out: Arc<AtomicIsize>,
) {
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let cls_name = to_wide_null("RewindToastOverlayClass");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst.into(),
            hIcon: HICON::default(),
            hCursor: HCURSOR::default(),
            lpszClassName: PCWSTR(cls_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let title = to_wide_null("Rewind Toast");
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            PCWSTR(cls_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            0,
            0,
            LOGICAL_TOAST_W,
            LOGICAL_TOAST_H,
            None,
            None,
            hinst,
            None,
        ) else {
            return;
        };

        apply_capture_exclusion(hwnd, config.exclude_from_capture);

        STATE_CELL.with(|cell| {
            *cell.borrow_mut() = Some(OverlayState::new(config, rx));
        });
        hwnd_out.store(hwnd.0 as isize, Ordering::Release);

        // Drain any commands sent before hwnd_out was published
        STATE_CELL.with(|cell| {
            if let Some(st) = cell.borrow_mut().as_mut() {
                st.drain_commands(hwnd);
            }
        });

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        hwnd_out.store(0, Ordering::Release);
        let _ = DestroyWindow(hwnd);
        STATE_CELL.with(|cell| {
            *cell.borrow_mut() = None;
        });
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_APP_OVERLAY_CMD => {
            STATE_CELL.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.drain_commands(hwnd);
                }
            });
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_TIMER => {
            STATE_CELL.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.on_timer(hwnd, wparam.0);
                }
            });
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn apply_capture_exclusion(hwnd: HWND, exclude: bool) {
    let affinity = if exclude {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    };
    unsafe {
        if let Err(e) = SetWindowDisplayAffinity(hwnd, affinity) {
            crate::log::warn(
                "overlay",
                &format!("SetWindowDisplayAffinity({exclude}) failed: {e}"),
            );
        }
    }
}

pub fn compute_toast_rect(
    work_area: RECT,
    w: i32,
    h: i32,
    margin: i32,
    pos: OverlayPosition,
) -> RECT {
    let (left, top) = match pos {
        OverlayPosition::TopLeft => (work_area.left + margin, work_area.top + margin),
        OverlayPosition::TopRight => (work_area.right - w - margin, work_area.top + margin),
        OverlayPosition::BottomLeft => (work_area.left + margin, work_area.bottom - h - margin),
        OverlayPosition::BottomRight => (work_area.right - w - margin, work_area.bottom - h - margin),
    };
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

fn active_monitor_work_area_and_dpi() -> (RECT, u32) {
    unsafe {
        let fg = GetForegroundWindow();
        let hmon = if !fg.0.is_null() {
            MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST)
        } else {
            MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
        };
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work = if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            mi.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        };
        let dpi = query_monitor_dpi(hmon);
        (work, dpi)
    }
}

fn query_monitor_dpi(hmon: windows::Win32::Graphics::Gdi::HMONITOR) -> u32 {
    #[link(name = "shcore")]
    extern "system" {
        fn GetDpiForMonitor(
            hmonitor: windows::Win32::Graphics::Gdi::HMONITOR,
            dpi_type: i32,
            dpi_x: *mut u32,
            dpi_y: *mut u32,
        ) -> i32;
    }
    let mut dx = 96_u32;
    let mut dy = 96_u32;
    unsafe {
        if GetDpiForMonitor(hmon, 0, &mut dx, &mut dy) == 0 && dx >= 72 {
            return dx;
        }
    }
    96
}

fn create_toast_fonts(dpi: u32) -> (HFONT, HFONT) {
    let scale = dpi as f32 / 96.0;
    let title_h = -((13.5 * scale).round() as i32);
    let sub_h = -((12.0 * scale).round() as i32);
    let face = to_wide_null("Segoe UI");
    unsafe {
        let tf = CreateFontW(
            title_h,
            0,
            0,
            0,
            600,
            0,
            0,
            0,
            0,
            0,
            0,
            ANTIALIASED_QUALITY.0 as u32,
            0,
            PCWSTR(face.as_ptr()),
        );
        let sf = CreateFontW(
            sub_h,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            0,
            0,
            0,
            ANTIALIASED_QUALITY.0 as u32,
            0,
            PCWSTR(face.as_ptr()),
        );
        (tf, sf)
    }
}

/// Renders an SDF anti-aliased premultiplied-alpha rounded toast DIB with soft drop shadow,
/// top-edge glass rim, left accent icon badge + checkmark, slim bottom accent bar, and Segoe UI text.
#[allow(clippy::too_many_arguments)]
fn render_toast_dib(
    card_w: i32,
    card_h: i32,
    pad: i32,
    scale: f32,
    title: &str,
    subtitle: Option<&str>,
    accent_rgb: [u8; 3],
    title_font: HFONT,
    sub_font: HFONT,
) -> Option<RaiiDib> {
    let w = card_w + pad * 2;
    let h = card_h + pad * 2;
    let (mut dib, bits) = RaiiDib::new(w, h)?;
    if bits.is_null() {
        return None;
    }
    let bar_inset = (14.0 * scale).round() as i32;
    let bar_y0 = pad + card_h - (4.5 * scale).round() as i32;
    let bar_y1 = (bar_y0 + (2.0 * scale).round().max(2.0) as i32).min(pad + card_h - 2);
    dib.bar_x0 = pad + bar_inset;
    dib.bar_x1 = pad + card_w - bar_inset;
    dib.bar_y0 = bar_y0;
    dib.bar_y1 = bar_y1;
    dib.accent_rgb = accent_rgb;

    let len = (w as usize) * (h as usize) * 4;
    let buf = unsafe { std::slice::from_raw_parts_mut(bits, len) };

    let radius = 14.0 * scale;
    let half_cw = card_w as f32 * 0.5;
    let half_ch = card_h as f32 * 0.5;
    let card_cx = pad as f32 + half_cw;
    let card_cy = pad as f32 + half_ch;
    let border_w = 1.0 * scale;
    let shadow_falloff = (3.8 * scale).max(1.0);

    // Left 30x30 rounded icon badge
    let badge_cx = pad as f32 + 29.0 * scale;
    let badge_cy = card_cy;
    let badge_half = 15.0 * scale;
    let badge_rad = 8.0 * scale;
    let glow_falloff = (14.0 * scale).max(1.0);

    // Checkmark vertices relative to badge center
    let ck_a = (badge_cx - 5.2 * scale, badge_cy + 0.3 * scale);
    let ck_b = (badge_cx - 1.2 * scale, badge_cy + 4.3 * scale);
    let ck_c = (badge_cx + 5.8 * scale, badge_cy - 3.7 * scale);
    let ck_r = (1.35 * scale).max(1.0);

    // Slim bottom accent line
    let bar_half_w = half_cw - 14.0 * scale;
    let bar_half_h = 1.0 * scale;
    let bar_cy = pad as f32 + card_h as f32 - 3.5 * scale;

    for y in 0..h {
        let fy = y as f32 + 0.5;
        let py = fy - card_cy;
        let y_grad = ((fy - pad as f32) / card_h as f32).clamp(0.0, 1.0);
        let top_rim = (1.0 - ((fy - pad as f32 - 1.0).abs() / (1.3 * scale))).clamp(0.0, 1.0);

        for x in 0..w {
            let fx = x as f32 + 0.5;
            let px = fx - card_cx;
            let dist = sd_rounded_box(px, py, half_cw - 0.5, half_ch - 0.5, radius);
            let cov = (0.5 - dist).clamp(0.0, 1.0);
            let off = ((y as usize) * (w as usize) + (x as usize)) * 4;

            if cov <= 0.001 {
                if dist > 0.0 && dist < pad as f32 {
                    let s_cov = (0.40 * (-dist / shadow_falloff).exp()
                        * (1.0 - (dist / pad as f32).powi(2)))
                    .clamp(0.0, 1.0);
                    buf[off..off + 4].copy_from_slice(&[0, 0, 0, (s_cov * 255.0).round() as u8]);
                } else {
                    buf[off..off + 4].copy_from_slice(&[0, 0, 0, 0]);
                }
                continue;
            }

            // Vertical dark gradient (#1A1A20 -> #101014) + inner border (#2E2E35)
            let base_r = lerp(26.0, 16.0, y_grad);
            let base_g = lerp(26.0, 16.0, y_grad);
            let base_b = lerp(32.0, 20.0, y_grad);
            let is_border = ((dist + border_w).max(0.0) / border_w).clamp(0.0, 1.0);
            let mut r = lerp(base_r, 46.0, is_border);
            let mut g = lerp(base_g, 46.0, is_border);
            let mut b = lerp(base_b, 53.0, is_border);

            // Crisp top-edge glass highlight
            if top_rim > 0.0 && is_border < 0.5 {
                let rim_a = top_rim * 0.10;
                r = lerp(r, 255.0, rim_a);
                g = lerp(g, 255.0, rim_a);
                b = lerp(b, 255.0, rim_a);
            }

            // Soft radial accent glow behind left icon badge
            let g_dist = ((fx - badge_cx).powi(2) + (fy - badge_cy).powi(2)).sqrt();
            let glow_a = (0.14 * (-g_dist / glow_falloff).exp()).clamp(0.0, 0.14);
            if glow_a > 0.002 {
                r = lerp(r, accent_rgb[0] as f32, glow_a);
                g = lerp(g, accent_rgb[1] as f32, glow_a);
                b = lerp(b, accent_rgb[2] as f32, glow_a);
            }

            // Rounded 30x30 left accent badge
            let b_dist = sd_rounded_box(fx - badge_cx, fy - badge_cy, badge_half, badge_half, badge_rad);
            let b_cov = (0.5 - b_dist).clamp(0.0, 1.0);
            if b_cov > 0.0 {
                let b_border = ((b_dist + border_w).max(0.0) / border_w).clamp(0.0, 1.0);
                let fill_a = lerp(0.18, 0.55, b_border) * b_cov;
                r = lerp(r, accent_rgb[0] as f32, fill_a);
                g = lerp(g, accent_rgb[1] as f32, fill_a);
                b = lerp(b, accent_rgb[2] as f32, fill_a);

                let d1 = sd_segment((fx, fy), ck_a, ck_b);
                let d2 = sd_segment((fx, fy), ck_b, ck_c);
                let ck_cov = (0.5 - (d1.min(d2) - ck_r)).clamp(0.0, 1.0);
                if ck_cov > 0.0 {
                    r = lerp(r, accent_rgb[0] as f32, ck_cov);
                    g = lerp(g, accent_rgb[1] as f32, ck_cov);
                    b = lerp(b, accent_rgb[2] as f32, ck_cov);
                }
            }

            // Slim bottom accent line
            let line_dist = sd_rounded_box(px, fy - bar_cy, bar_half_w, bar_half_h, bar_half_h);
            let line_cov = (0.5 - line_dist).clamp(0.0, 1.0);
            if line_cov > 0.0 {
                let la = line_cov * 0.72;
                r = lerp(r, accent_rgb[0] as f32, la);
                g = lerp(g, accent_rgb[1] as f32, la);
                b = lerp(b, accent_rgb[2] as f32, la);
            }

            let a_u8 = (cov * 255.0).round() as u8;
            buf[off] = (b * cov).round() as u8;
            buf[off + 1] = (g * cov).round() as u8;
            buf[off + 2] = (r * cov).round() as u8;
            buf[off + 3] = a_u8;
        }
    }

    if let Some((text_dib, text_bits)) = RaiiDib::new(w, h) {
        if !text_bits.is_null() {
            let tbuf = unsafe { std::slice::from_raw_parts_mut(text_bits, len) };
            tbuf.fill(0);

            let text_left = pad + (54.0 * scale).round() as i32;
            let text_right = pad + card_w - (16.0 * scale).round() as i32;
            let split_y = pad + (34.0 * scale).round() as i32;
            unsafe {
                let _ = SetBkMode(text_dib.dc, TRANSPARENT);
                let _ = SetTextColor(text_dib.dc, COLORREF(0x00FFFFFF));

                let old_f = SelectObject(text_dib.dc, HGDIOBJ(title_font.0));
                if let Some(sub) = subtitle.filter(|s| !s.trim().is_empty()) {
                    let mut tr = RECT {
                        left: text_left,
                        top: pad + (11.0 * scale).round() as i32,
                        right: text_right,
                        bottom: split_y,
                    };
                    let mut tw = to_wide_null(title);
                    let tlen = tw.len().saturating_sub(1);
                    let _ = DrawTextW(
                        text_dib.dc,
                        &mut tw[..tlen],
                        &mut tr,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );

                    let _ = SelectObject(text_dib.dc, HGDIOBJ(sub_font.0));
                    let mut sr = RECT {
                        left: text_left,
                        top: split_y,
                        right: text_right,
                        bottom: pad + (54.0 * scale).round() as i32,
                    };
                    let mut sw = to_wide_null(sub);
                    let slen = sw.len().saturating_sub(1);
                    let _ = DrawTextW(
                        text_dib.dc,
                        &mut sw[..slen],
                        &mut sr,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                    let _ = SelectObject(text_dib.dc, old_f);

                    composite_text_mask(buf, tbuf, w, h, split_y);
                } else {
                    let mut tr = RECT {
                        left: text_left,
                        top: pad,
                        right: text_right,
                        bottom: pad + card_h,
                    };
                    let mut tw = to_wide_null(title);
                    let tlen = tw.len().saturating_sub(1);
                    let _ = DrawTextW(
                        text_dib.dc,
                        &mut tw[..tlen],
                        &mut tr,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                    let _ = SelectObject(text_dib.dc, old_f);

                    composite_text_mask(buf, tbuf, w, h, pad + card_h);
                }
            }
        }
    }

    dib.update_countdown_bar(1.0);
    Some(dib)
}

fn composite_text_mask(card_bgra: &mut [u8], mask_bgra: &[u8], w: i32, h: i32, split_y: i32) {
    let w_us = w as usize;
    for y in 0..h {
        let is_title = y < split_y;
        let (tr, tg, tb) = if is_title {
            (244.0_f32, 244.0_f32, 246.0_f32) // #F4F4F6
        } else {
            (161.0_f32, 161.0_f32, 170.0_f32) // #A1A1AA
        };
        let row_off = (y as usize) * w_us * 4;
        for x in 0..w_us {
            let off = row_off + x * 4;
            let cov = mask_bgra[off + 1] as f32 / 255.0;
            if cov <= 0.005 {
                continue;
            }
            let bg_a = card_bgra[off + 3] as f32 / 255.0;
            if bg_a <= 0.01 {
                continue;
            }
            let inv = 1.0 - cov;
            card_bgra[off] = ((card_bgra[off] as f32 * inv + tb * cov * bg_a).round()).min(255.0) as u8;
            card_bgra[off + 1] = ((card_bgra[off + 1] as f32 * inv + tg * cov * bg_a).round()).min(255.0) as u8;
            card_bgra[off + 2] = ((card_bgra[off + 2] as f32 * inv + tr * cov * bg_a).round()).min(255.0) as u8;
        }
    }
}

/// Renders the compact Medal-style top-center pill (`~236x46` + shadow):
/// left white Rewind double-chevron mark, centered white label, right lime scissors icon.
fn render_medal_pill_dib(
    card_w: i32,
    card_h: i32,
    pad: i32,
    scale: f32,
    title: &str,
    title_font: HFONT,
) -> Option<RaiiDib> {
    let w = card_w + pad * 2;
    let h = card_h + pad * 2;
    let (dib, bits) = RaiiDib::new(w, h)?;
    if bits.is_null() {
        return None;
    }
    let len = (w as usize) * (h as usize) * 4;
    let buf = unsafe { std::slice::from_raw_parts_mut(bits, len) };

    let radius = 12.0 * scale;
    let half_cw = card_w as f32 * 0.5;
    let half_ch = card_h as f32 * 0.5;
    let card_cx = pad as f32 + half_cw;
    let card_cy = pad as f32 + half_ch;
    let border_w = 1.0 * scale;
    let shadow_falloff = (3.8 * scale).max(1.0);

    // Left white Rewind emblem (double-chevron <<)
    let logo_cx = pad as f32 + 24.0 * scale;
    let logo_cy = card_cy;
    let chev_r = (1.55 * scale).max(1.1);
    let c1_top = (logo_cx - 1.0 * scale, logo_cy - 5.5 * scale);
    let c1_mid = (logo_cx - 6.5 * scale, logo_cy);
    let c1_bot = (logo_cx - 1.0 * scale, logo_cy + 5.5 * scale);
    let c2_top = (logo_cx + 6.0 * scale, logo_cy - 5.5 * scale);
    let c2_mid = (logo_cx + 0.5 * scale, logo_cy);
    let c2_bot = (logo_cx + 6.0 * scale, logo_cy + 5.5 * scale);

    // Right lime scissors (#84CC16 -> [132, 204, 22])
    let sc_cx = pad as f32 + card_w as f32 - 22.0 * scale;
    let sc_cy = card_cy;
    let ring_r = 2.6 * scale;
    let ring_stroke = (1.1 * scale).max(0.9);
    let ring1 = (sc_cx - 3.6 * scale, sc_cy - 3.2 * scale);
    let ring2 = (sc_cx - 3.6 * scale, sc_cy + 3.2 * scale);
    let blade_r = (0.95 * scale).max(0.8);

    for y in 0..h {
        let fy = y as f32 + 0.5;
        let py = fy - card_cy;
        for x in 0..w {
            let fx = x as f32 + 0.5;
            let px = fx - card_cx;
            let dist = sd_rounded_box(px, py, half_cw - 0.5, half_ch - 0.5, radius);
            let cov = (0.5 - dist).clamp(0.0, 1.0);
            let off = ((y as usize) * (w as usize) + (x as usize)) * 4;

            if cov <= 0.001 {
                if dist > 0.0 && dist < pad as f32 {
                    let s_cov = (0.38 * (-dist / shadow_falloff).exp()
                        * (1.0 - (dist / pad as f32).powi(2)))
                    .clamp(0.0, 1.0);
                    buf[off..off + 4].copy_from_slice(&[0, 0, 0, (s_cov * 255.0).round() as u8]);
                } else {
                    buf[off..off + 4].copy_from_slice(&[0, 0, 0, 0]);
                }
                continue;
            }

            let is_border = ((dist + border_w).max(0.0) / border_w).clamp(0.0, 1.0);
            let mut r = lerp(22.0, 42.0, is_border);
            let mut g = lerp(22.0, 42.0, is_border);
            let mut b = lerp(25.0, 46.0, is_border);

            let d_logo = sd_segment((fx, fy), c1_top, c1_mid)
                .min(sd_segment((fx, fy), c1_mid, c1_bot))
                .min(sd_segment((fx, fy), c2_top, c2_mid))
                .min(sd_segment((fx, fy), c2_mid, c2_bot));
            let logo_cov = (0.5 - (d_logo - chev_r)).clamp(0.0, 1.0);
            if logo_cov > 0.0 {
                r = lerp(r, 244.0, logo_cov);
                g = lerp(g, 244.0, logo_cov);
                b = lerp(b, 246.0, logo_cov);
            }

            let dr1 = ((((fx - ring1.0).powi(2) + (fy - ring1.1).powi(2)).sqrt() - ring_r).abs()
                - ring_stroke)
                .max(-10.0);
            let dr2 = ((((fx - ring2.0).powi(2) + (fy - ring2.1).powi(2)).sqrt() - ring_r).abs()
                - ring_stroke)
                .max(-10.0);
            let db1 = sd_segment(
                (fx, fy),
                (sc_cx - 1.5 * scale, sc_cy - 2.0 * scale),
                (sc_cx + 5.5 * scale, sc_cy + 3.2 * scale),
            ) - blade_r;
            let db2 = sd_segment(
                (fx, fy),
                (sc_cx - 1.5 * scale, sc_cy + 2.0 * scale),
                (sc_cx + 5.5 * scale, sc_cy - 3.2 * scale),
            ) - blade_r;
            let sc_cov = (0.5 - dr1.min(dr2).min(db1).min(db2)).clamp(0.0, 1.0);
            if sc_cov > 0.0 {
                r = lerp(r, 132.0, sc_cov);
                g = lerp(g, 204.0, sc_cov);
                b = lerp(b, 22.0, sc_cov);
            }

            let a_u8 = (cov * 255.0).round() as u8;
            buf[off] = (b * cov).round() as u8;
            buf[off + 1] = (g * cov).round() as u8;
            buf[off + 2] = (r * cov).round() as u8;
            buf[off + 3] = a_u8;
        }
    }

    if let Some((text_dib, text_bits)) = RaiiDib::new(w, h) {
        if !text_bits.is_null() {
            let tbuf = unsafe { std::slice::from_raw_parts_mut(text_bits, len) };
            tbuf.fill(0);
            unsafe {
                let _ = SetBkMode(text_dib.dc, TRANSPARENT);
                let _ = SetTextColor(text_dib.dc, COLORREF(0x00FFFFFF));
                let old_f = SelectObject(text_dib.dc, HGDIOBJ(title_font.0));
                let mut tr = RECT {
                    left: pad + (40.0 * scale).round() as i32,
                    top: pad,
                    right: pad + card_w - (36.0 * scale).round() as i32,
                    bottom: pad + card_h,
                };
                let mut tw = to_wide_null(title);
                let tlen = tw.len().saturating_sub(1);
                let _ = DrawTextW(
                    text_dib.dc,
                    &mut tw[..tlen],
                    &mut tr,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                let _ = SelectObject(text_dib.dc, old_f);
                composite_text_mask(buf, tbuf, w, h, pad + card_h);
            }
        }
    }

    Some(dib)
}

#[inline]
fn sd_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let pax = p.0 - a.0;
    let pay = p.1 - a.1;
    let bax = b.0 - a.0;
    let bay = b.1 - a.1;
    let denom = (bax * bax + bay * bay).max(1e-6);
    let h = ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0);
    ((pax - bax * h).powi(2) + (pay - bay * h).powi(2)).sqrt()
}

#[inline]
fn sd_rounded_box(px: f32, py: f32, bx: f32, by: f32, r: f32) -> f32 {
    let qx = px.abs() - bx + r;
    let qy = py.abs() - by + r;
    let out_len = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let in_dist = qx.max(qy).min(0.0);
    out_len + in_dist - r
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corner_positioning_respects_work_area_and_margin() {
        let work = RECT {
            left: 1920,
            top: 0,
            right: 3840,
            bottom: 1040,
        };
        let tr = compute_toast_rect(work, 288, 60, 24, OverlayPosition::TopRight);
        assert_eq!((tr.left, tr.top, tr.right, tr.bottom), (3528, 24, 3816, 84));

        let bl = compute_toast_rect(work, 288, 60, 24, OverlayPosition::BottomLeft);
        assert_eq!((bl.left, bl.top, bl.right, bl.bottom), (1944, 956, 2232, 1016));
    }

    #[test]
    fn sdf_premultiplied_dib_renders_50_rapid_cycles_without_failure() {
        let (tf, sf) = create_toast_fonts(96);
        for i in 0..50 {
            let dib = render_toast_dib(
                308,
                68,
                10,
                1.0,
                "Clip Saved",
                Some(&format!("30s · 18.{i} MB")),
                [52, 211, 153],
                tf,
                sf,
            )
            .expect("render_toast_dib");
            assert_eq!((dib.w, dib.h), (328, 88));
            dib.update_countdown_bar(0.5);
        }
        unsafe {
            let _ = DeleteObject(HGDIOBJ(tf.0));
            let _ = DeleteObject(HGDIOBJ(sf.0));
        }
    }

    #[test]
    fn medal_corner_and_pill_dib_render() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let r = compute_toast_rect(work, 236, 46, 24, OverlayPosition::TopLeft);
        assert_eq!((r.left, r.top, r.right, r.bottom), (24, 24, 260, 70));

        let (tf, sf) = create_toast_fonts(96);
        let dib = render_medal_pill_dib(236, 46, 10, 1.0, "Saved the last 30s", tf)
            .expect("render_medal_pill_dib");
        assert_eq!((dib.w, dib.h), (256, 66));
        unsafe {
            let _ = DeleteObject(HGDIOBJ(tf.0));
            let _ = DeleteObject(HGDIOBJ(sf.0));
        }
    }
}
