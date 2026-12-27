use std::cell::RefCell;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::Instant;

use crate::arabic::has_arabic;
use crate::config::{OverlayConfig, OverlayPosition};
use crate::overlay::{OverlayCommand, WM_APP_OVERLAY_CMD};
use crate::win_ffi::{query_monitor_dpi, to_wide_null, TimerPeriodGuard};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW,
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, SelectObject, SetBkMode, SetTextColor,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    BLENDFUNCTION, CLEARTYPE_NATURAL_QUALITY, DIB_RGB_COLORS, DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_RTLREADING, DT_SINGLELINE, DT_VCENTER,
    DRAW_TEXT_FORMAT, HDC, HFONT, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTOPRIMARY, MONITOR_DEFAULTTONEAREST,
    TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
    GetMessageW, GetWindowRect, KillTimer, PostQuitMessage, RegisterClassExW, SetTimer,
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
const LOGICAL_PILL_H: i32 = 40;
const LOGICAL_PILL_MAX_W: i32 = 380;
const PILL_TEXT_X: f32 = 34.0;
const PILL_GAP: f32 = 10.0;
const PILL_END: f32 = 18.0;
const LOGICAL_MEDAL_W: i32 = 236;
const LOGICAL_MEDAL_H: i32 = 46;
const MEDAL_TEXT_LEFT: i32 = 40;
const MEDAL_TEXT_RIGHT: i32 = 36;
const LOGICAL_SHADOW_PAD: i32 = 10;
const LOGICAL_MARGIN: i32 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AnimPhase {
    Hidden,
    FadeIn,
    Hold,
    FadeOut,
}

pub(super) struct RaiiDib {
    pub(super) dc: HDC,
    bmp: HGDIOBJ,
    w: i32,
    h: i32,
}

impl RaiiDib {
    pub(super) fn new(w: i32, h: i32) -> Option<(Self, *mut u8)> {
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
                    w,
                    h,
                },
                ptr,
            ))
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
    animate: bool,
    title_font: HFONT,
    sub_font: HFONT,
    last_dpi: u32,
    timer_1ms: Option<TimerPeriodGuard>,
}

impl OverlayState {
    fn new(config: OverlayConfig, rx: Receiver<OverlayCommand>) -> Self {
        let (title_font, sub_font) = create_toast_fonts(96);
        Self {
            animate: config.animate_fade,
            config,
            rx,
            dib: None,
            base_rect: RECT::default(),
            phase: AnimPhase::Hidden,
            anim_start: Instant::now(),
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
                    dot_rgb,
                } => {
                    self.show_toast(hwnd, &title, subtitle.as_deref(), dot_rgb);
                }
            }
        }
    }

    fn show_toast(
        &mut self,
        hwnd: HWND,
        title: &str,
        subtitle: Option<&str>,
        dot_rgb: [u8; 3],
    ) {
        let subtitle = subtitle.map(str::trim).filter(|s| !s.is_empty());
        let (work_rect, dpi, over_fullscreen) = active_monitor_work_area_and_dpi();
        self.animate = self.config.animate_fade && !over_fullscreen;
        self.ensure_fonts_for_dpi(dpi);
        let scale = dpi as f32 / 96.0;
        let pad = (LOGICAL_SHADOW_PAD as f32 * scale).round() as i32;
        let margin = (LOGICAL_MARGIN as f32 * scale).round() as i32;
        let (card_w, card_h) = if self.config.medal_style {
            (
                medal_pill_width(scale, title, self.title_font),
                (LOGICAL_MEDAL_H as f32 * scale).round() as i32,
            )
        } else {
            (
                pill_width(scale, title, subtitle, self.title_font, self.sub_font),
                (LOGICAL_PILL_H as f32 * scale).round() as i32,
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
            render_pill_dib(
                card_w,
                card_h,
                pad,
                scale,
                title,
                subtitle,
                dot_rgb,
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

        if self.animate {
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
            if self.animate {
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
                        self.timer_1ms = None;
                        unsafe {
                            let _ = KillTimer(hwnd, TIMER_ANIM);
                            let _ = SetTimer(hwnd, TIMER_HIDE, self.config.duration_ms, None);
                        }
                    }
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
                AnimPhase::Hold | AnimPhase::Hidden => unsafe {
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
            LOGICAL_PILL_MAX_W,
            LOGICAL_PILL_H,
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

fn active_monitor_work_area_and_dpi() -> (RECT, u32, bool) {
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
        let mut over_fullscreen = false;
        let work = if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            let mut window = RECT::default();
            over_fullscreen = GetWindowRect(fg, &mut window).is_ok() && window == mi.rcMonitor;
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
        (work, dpi, over_fullscreen)
    }
}

fn create_toast_fonts(dpi: u32) -> (HFONT, HFONT) {
    let scale = dpi as f32 / 96.0;
    let title_h = -((13.5 * scale).round() as i32);
    let sub_h = -((13.0 * scale).round() as i32);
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
            CLEARTYPE_NATURAL_QUALITY,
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
            CLEARTYPE_NATURAL_QUALITY,
            0,
            PCWSTR(face.as_ptr()),
        );
        (tf, sf)
    }
}

fn text_width(font: HFONT, text: &str) -> i32 {
    let mut wide = to_wide_null(text);
    let len = wide.len().saturating_sub(1);
    let mut r = RECT::default();
    unsafe {
        let dc = CreateCompatibleDC(HDC::default());
        if dc.0.is_null() {
            return 0;
        }
        let old = SelectObject(dc, HGDIOBJ(font.0));
        let _ = DrawTextW(dc, &mut wide[..len], &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        let _ = SelectObject(dc, old);
        let _ = DeleteDC(dc);
    }
    r.right
}

fn pill_width(
    scale: f32,
    title: &str,
    subtitle: Option<&str>,
    title_font: HFONT,
    sub_font: HFONT,
) -> i32 {
    let px = |v: f32| (v * scale).round() as i32;
    let sub = subtitle.map_or(0, |s| px(PILL_GAP) + text_width(sub_font, s));
    (px(PILL_TEXT_X) + text_width(title_font, title) + sub + px(PILL_END))
        .min(px(LOGICAL_PILL_MAX_W as f32))
}

fn medal_pill_width(scale: f32, title: &str, title_font: HFONT) -> i32 {
    let px = |v: i32| (v as f32 * scale).round() as i32;
    (px(MEDAL_TEXT_LEFT + MEDAL_TEXT_RIGHT) + text_width(title_font, title))
        .clamp(px(LOGICAL_MEDAL_W), px(LOGICAL_PILL_MAX_W))
}

fn reading_order(text: &str) -> DRAW_TEXT_FORMAT {
    if has_arabic(text) {
        DT_RTLREADING
    } else {
        DT_LEFT
    }
}

#[allow(clippy::too_many_arguments)]
fn render_pill_dib(
    card_w: i32,
    card_h: i32,
    pad: i32,
    scale: f32,
    title: &str,
    subtitle: Option<&str>,
    dot_rgb: [u8; 3],
    title_font: HFONT,
    sub_font: HFONT,
) -> Option<RaiiDib> {
    let w = card_w + pad * 2;
    let h = card_h + pad * 2;
    let (dib, bits) = RaiiDib::new(w, h)?;
    if bits.is_null() {
        return None;
    }
    let len = (w as usize) * (h as usize) * 4;
    let buf = unsafe { std::slice::from_raw_parts_mut(bits, len) };

    let half_cw = card_w as f32 * 0.5;
    let half_ch = card_h as f32 * 0.5;
    let card_cx = pad as f32 + half_cw;
    let card_cy = pad as f32 + half_ch;
    let shadow_falloff = (3.8 * scale).max(1.0);
    let rtl = has_arabic(title) || subtitle.is_some_and(has_arabic);
    let dot_x = pad as f32 + 20.0 * scale;
    let dot_x = if rtl { w as f32 - dot_x } else { dot_x };

    for y in 0..h {
        let fy = y as f32 + 0.5;
        for x in 0..w {
            let fx = x as f32 + 0.5;
            let dist = sd_rounded_box(
                fx - card_cx,
                fy - card_cy,
                half_cw - 0.5,
                half_ch - 0.5,
                half_ch - 0.5,
            );
            let cov = (0.5 - dist).clamp(0.0, 1.0);
            let off = ((y as usize) * (w as usize) + (x as usize)) * 4;
            if cov <= 0.001 {
                if dist < pad as f32 {
                    let shade = 0.40
                        * (-dist / shadow_falloff).exp()
                        * (1.0 - (dist / pad as f32).powi(2));
                    buf[off + 3] = (shade.clamp(0.0, 1.0) * 255.0).round() as u8;
                }
                continue;
            }
            let edge = ((dist + scale) / scale).clamp(0.0, 1.0);
            let dot = ((fx - dot_x).powi(2) + (fy - card_cy).powi(2)).sqrt();
            let dot_cov = (0.5 - (dot - 4.0 * scale)).clamp(0.0, 1.0);
            for (i, channel) in dot_rgb.iter().rev().enumerate() {
                let v = lerp(lerp(20.0, 38.0, edge), *channel as f32, dot_cov);
                buf[off + i] = (v * cov).round() as u8;
            }
            buf[off + 3] = (cov * 255.0).round() as u8;
        }
    }

    if let Some((text_dib, text_bits)) = RaiiDib::new(w, h) {
        if !text_bits.is_null() {
            let tbuf = unsafe { std::slice::from_raw_parts_mut(text_bits, len) };
            tbuf.fill(0);
            let px = |v: f32| (v * scale).round() as i32;
            let left = pad + px(PILL_TEXT_X);
            let end = pad + card_w - px(PILL_END);
            let title_end = (left + text_width(title_font, title)).min(end);
            let sub_left = title_end + px(PILL_GAP);
            unsafe {
                let _ = SetBkMode(text_dib.dc, TRANSPARENT);
                let _ = SetTextColor(text_dib.dc, COLORREF(0x00FFFFFF));
                let line = |font: HFONT, text: &str, left: i32, right: i32| {
                    if right <= left {
                        return;
                    }
                    let old = SelectObject(text_dib.dc, HGDIOBJ(font.0));
                    let mut wide = to_wide_null(text);
                    let len = wide.len().saturating_sub(1);
                    let (left, right, align) = if rtl {
                        (w - right, w - left, DT_RIGHT)
                    } else {
                        (left, right, DT_LEFT)
                    };
                    let mut r = RECT {
                        left,
                        top: pad,
                        right,
                        bottom: pad + card_h,
                    };
                    let _ = DrawTextW(
                        text_dib.dc,
                        &mut wide[..len],
                        &mut r,
                        align | reading_order(text) | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                    );
                    let _ = SelectObject(text_dib.dc, old);
                };
                line(title_font, title, left, title_end);
                if let Some(sub) = subtitle {
                    line(sub_font, sub, sub_left, end);
                }
            }
            let title_x = if rtl { w - sub_left..w } else { 0..sub_left };
            composite_text_mask(buf, tbuf, w, h, title_x, [255.0; 3]);
        }
    }
    Some(dib)
}

fn composite_text_mask(
    card_bgra: &mut [u8],
    mask_bgra: &[u8],
    w: i32,
    h: i32,
    title_x: std::ops::Range<i32>,
    title_rgb: [f32; 3],
) {
    let w_us = w as usize;
    for y in 0..h {
        let row_off = (y as usize) * w_us * 4;
        for x in 0..w_us {
            let [tr, tg, tb] = if title_x.contains(&(x as i32)) {
                title_rgb
            } else {
                [153.0; 3]
            };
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
                    left: pad + (MEDAL_TEXT_LEFT as f32 * scale).round() as i32,
                    top: pad,
                    right: pad + card_w - (MEDAL_TEXT_RIGHT as f32 * scale).round() as i32,
                    bottom: pad + card_h,
                };
                let mut tw = to_wide_null(title);
                let tlen = tw.len().saturating_sub(1);
                let _ = DrawTextW(
                    text_dib.dc,
                    &mut tw[..tlen],
                    &mut tr,
                    DT_CENTER | reading_order(title) | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                let _ = SelectObject(text_dib.dc, old_f);
                composite_text_mask(buf, tbuf, w, h, 0..w, [244.0, 244.0, 246.0]);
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
    use windows::Win32::Graphics::Gdi::GetPixel;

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
    fn pill_fits_its_text_and_shows_the_dot() {
        let (tf, sf) = create_toast_fonts(96);
        let short = pill_width(1.0, "Bookmark Added", None, tf, sf);
        let saved = pill_width(1.0, "Clip Saved", Some("30s · 18.4 MB"), tf, sf);
        let long = "A very long game name ".repeat(12);
        let capped = pill_width(1.0, "Recording Started", Some(&long), tf, sf);
        assert!(short < saved && saved < capped, "{short} {saved} {capped}");
        assert_eq!(capped, LOGICAL_PILL_MAX_W);

        for (w, sub) in [(saved, "30s · 18.4 MB"), (capped, long.as_str())] {
            let dot = crate::overlay::DOT_SAVED;
            let dib = render_pill_dib(w, 40, 10, 1.0, "Clip Saved", Some(sub), dot, tf, sf)
                .expect("render_pill_dib");
            assert_eq!((dib.w, dib.h), (w + 20, 60));
            let at = |x: i32, y: i32| pixel(&dib, x, y);
            assert_eq!(at(30, 30), dot);
            assert_eq!(at(10 + w / 2, 14), [20; 3]);
            assert_eq!(at(0, 0), [0; 3]);
            let end_is_clear = (16..44).all(|y| at(10 + w - 14, y) == at(10 + w - 14, 30));
            assert!(end_is_clear, "text runs into the end of the pill");
        }
        unsafe {
            let _ = DeleteObject(HGDIOBJ(tf.0));
            let _ = DeleteObject(HGDIOBJ(sf.0));
        }
    }

    fn pixel(dib: &RaiiDib, x: i32, y: i32) -> [u8; 3] {
        let c = unsafe { GetPixel(dib.dc, x, y) }.0;
        [c as u8, (c >> 8) as u8, (c >> 16) as u8]
    }

    #[test]
    fn arabic_pill_is_mirrored_and_long_medal_titles_fit() {
        let (tf, sf) = create_toast_fonts(96);
        let (title, sub, dot) = ("تم حفظ المقطع", "Valorant", crate::overlay::DOT_SAVED);
        let w = pill_width(1.0, title, Some(sub), tf, sf);
        let dib = render_pill_dib(w, 40, 10, 1.0, title, Some(sub), dot, tf, sf)
            .expect("render_pill_dib");
        assert_eq!(pixel(&dib, w + 20 - 31, 30), dot);
        assert_ne!(pixel(&dib, 30, 30), dot);

        assert_eq!(medal_pill_width(1.0, "Saved the last 30s", tf), LOGICAL_MEDAL_W);
        let long = "Αποθηκεύτηκαν τα τελευταία 30 δ.";
        let w = medal_pill_width(1.0, long, tf);
        assert!(text_width(tf, long) + 76 <= w && w <= LOGICAL_PILL_MAX_W, "{w}");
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
