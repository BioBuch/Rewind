#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::cell::RefCell;
use std::ptr::null_mut;
use std::time::Instant;

use rewind::audio::{play_sound_cue, SoundCueKind};
use rewind::config::AppConfig;
use rewind::i18n::{native, native_is_rtl, set_native_lang};
use rewind::snip::{bgra_to_dib_bytes, encode_bgra_to_png_lossless, save_lossless_png, SnipRect};
use rewind::win_ffi::{copy_lossless_image_to_clipboard, enable_per_monitor_dpi_awareness, to_wide_null};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, COLORREF, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    AlphaBlend, BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection,
    CreateFontW, CreatePen, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint,
    EnumDisplayMonitors, GetDC, InvalidateRect, LineTo, MoveToEx, ReleaseDC, RoundRect,
    SelectObject, SetBkMode, SetTextColor, UpdateWindow, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    BLENDFUNCTION, CAPTUREBLT, DIB_RGB_COLORS, DT_CALCRECT, DT_CENTER, DT_LEFT,
    DT_RTLREADING, DT_SINGLELINE, DT_VCENTER, HBITMAP,
    HDC, HFONT, HGDIOBJ, MONITORINFO, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    EnumWindows, GetCursorPos, GetSystemMetrics, GetWindowLongPtrW, IsIconic, IsWindowVisible,
    KillTimer, LoadCursorW, PeekMessageW, PostQuitMessage, RegisterClassExW, SetCursor,
    SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, TranslateMessage, WaitMessage,
    CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, GWL_EXSTYLE, HWND_TOPMOST, IDC_ARROW, IDC_CROSS, MSG,
    PM_REMOVE, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    SWP_SHOWWINDOW, SW_SHOW, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_PAINT, WM_QUIT, WM_RBUTTONDOWN, WM_TIMER, WNDCLASSEXW, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

#[link(name = "dwmapi")]
extern "system" {
    fn DwmGetWindowAttribute(
        hwnd: HWND,
        dw_attribute: u32,
        pv_attribute: *mut std::ffi::c_void,
        cb_attribute: u32,
    ) -> i32;
    fn DwmFlush() -> i32;
}

const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;
const DWMWA_CLOAKED: u32 = 14;
const TIMER_INTRO: usize = 1;
const INTRO_DURATION_SECS: f32 = 0.14;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SnipMode {
    Region,
    Window,
    Display,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BtnAction {
    ModeRegion,
    ModeWindow,
    ModeDisplay,
    Close,
}

const TOOLBAR: [(&str, i32, BtnAction, i32); 4] = [
    ("Region", 72, BtnAction::ModeRegion, 4),
    ("Window", 74, BtnAction::ModeWindow, 4),
    ("Display", 72, BtnAction::ModeDisplay, 8),
    ("X", 34, BtnAction::Close, 0),
];

fn toolbar_layout(font: HFONT, rtl: bool) -> (i32, [(i32, i32); 4]) {
    let mut at = 6;
    let mut places = TOOLBAR.map(|(label, min_w, _, gap)| {
        let w = min_w.max(label_width(font, native(label)) + 20);
        let x = at;
        at += w + gap;
        (x, w)
    });
    let bar_w = at + 2;
    if rtl {
        places = places.map(|(x, w)| (bar_w - x - w, w));
    }
    (bar_w, places)
}

fn label_width(font: HFONT, label: &str) -> i32 {
    let mut wide = to_wide_null(label);
    let len = wide.len().saturating_sub(1);
    let mut r = RECT::default();
    unsafe {
        let dc = CreateCompatibleDC(HDC::default());
        let old = SelectObject(dc, HGDIOBJ(font.0));
        let _ = DrawTextW(dc, &mut wide[..len], &mut r, DT_CALCRECT | DT_SINGLELINE);
        let _ = SelectObject(dc, old);
        let _ = DeleteDC(dc);
    }
    r.right
}

fn toolbar_font() -> HFONT {
    let font_name = to_wide_null("Segoe UI");
    unsafe { CreateFontW(-13, 0, 0, 0, 600, 0, 0, 0, 0, 0, 0, 5, 0, PCWSTR(font_name.as_ptr())) }
}

struct ToolbarBtn {
    rect: SnipRect,
    label: &'static str,
    action: BtnAction,
    active: bool,
}

struct SnipApp {
    cfg: AppConfig,
    accent_bgr: u32,
    vx: i32,
    vy: i32,
    vw: u32,
    vh: u32,
    orig_dc: HDC,
    orig_bmp: HGDIOBJ,
    dim_dc: HDC,
    dim_bmp: HGDIOBJ,
    tint_dc: HDC,
    tint_bmp: HGDIOBJ,
    back_dc: HDC,
    back_bmp: HGDIOBJ,
    font: HFONT,
    monitors: Vec<SnipRect>,
    windows: Vec<SnipRect>,
    toolbar_rect: SnipRect,
    buttons: Vec<ToolbarBtn>,

    mode: SnipMode,
    hover_target: Option<SnipRect>,
    prev_active_rect: Option<SnipRect>,
    dragging_select: bool,
    drag_start: (i32, i32),
    drag_end: (i32, i32),
    hovered_btn: Option<BtnAction>,
    intro_start: Instant,
    intro_done: bool,
    dirty_rect: Option<RECT>,
}

impl SnipApp {
    fn new(cfg: AppConfig) -> Option<Self> {
        let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
        let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1) as u32;
        let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1) as u32;

        let (orig_dc, orig_bmp) = capture_virtual_screen_ddb(vx, vy, vw, vh).or_else(|| {
            rewind::log::error("snip", &format!("capture_virtual_screen_ddb failed ({vw}x{vh} at {vx},{vy})"));
            None
        })?;
        let (tint_dc, tint_bmp) = create_1x1_black_dib().or_else(|| {
            rewind::log::error("snip", "create_1x1_black_dib failed");
            None
        })?;
        let (dim_dc, dim_bmp) = create_dimmed_ddb(orig_dc, tint_dc, vw, vh).or_else(|| {
            rewind::log::error("snip", &format!("create_dimmed_ddb failed ({vw}x{vh})"));
            None
        })?;
        let (back_dc, back_bmp) = create_screen_ddb(vw, vh).or_else(|| {
            rewind::log::error("snip", &format!("create_screen_ddb failed ({vw}x{vh})"));
            None
        })?;

        let monitors = enumerate_monitors(vx, vy);
        let windows = enumerate_visible_windows(vx, vy, vw as i32, vh as i32);

        let mut cursor = POINT::default();
        let _ = unsafe { GetCursorPos(&mut cursor) };
        let cx = cursor.x - vx;
        let cy = cursor.y - vy;
        let active_mon = monitors
            .iter()
            .copied()
            .find(|m| m.contains(cx, cy))
            .or_else(|| monitors.first().copied())
            .unwrap_or(SnipRect {
                x: 0,
                y: 0,
                w: vw as i32,
                h: vh as i32,
            });

        let font = toolbar_font();
        let (bar_w, _) = toolbar_layout(font, native_is_rtl());
        let bar_h = 40_i32;
        let toolbar_rect = SnipRect {
            x: active_mon.x + (active_mon.w - bar_w) / 2,
            y: active_mon.y + 18,
            w: bar_w,
            h: bar_h,
        };

        let [r, g, b] = cfg.effective_accent_rgb();
        let accent_bgr = ((b as u32) << 16) | ((g as u32) << 8) | (r as u32);

        let mut app = Self {
            cfg,
            accent_bgr,
            vx,
            vy,
            vw,
            vh,
            orig_dc,
            orig_bmp,
            dim_dc,
            dim_bmp,
            tint_dc,
            tint_bmp,
            back_dc,
            back_bmp,
            font,
            monitors,
            windows,
            toolbar_rect,
            buttons: Vec::new(),
            mode: SnipMode::Region,
            hover_target: None,
            prev_active_rect: None,
            dragging_select: false,
            drag_start: (0, 0),
            drag_end: (0, 0),
            hovered_btn: None,
            intro_start: Instant::now(),
            intro_done: false,
            dirty_rect: None,
        };
        app.rebuild_toolbar();
        Some(app)
    }

    fn rebuild_toolbar(&mut self) {
        let y = self.toolbar_rect.y + 5;
        let h = self.toolbar_rect.h - 10;
        let active = match self.mode {
            SnipMode::Region => BtnAction::ModeRegion,
            SnipMode::Window => BtnAction::ModeWindow,
            SnipMode::Display => BtnAction::ModeDisplay,
        };
        let (_, places) = toolbar_layout(self.font, native_is_rtl());
        self.buttons = TOOLBAR
            .into_iter()
            .zip(places)
            .map(|((label, _, action, _), (x, w))| ToolbarBtn {
                rect: SnipRect { x: self.toolbar_rect.x + x, y, w, h },
                label: native(label),
                action,
                active: action == active,
            })
            .collect();
    }

    fn commit(&self, hwnd: HWND, sel: SnipRect) {
        let clamped = sel.clamp_to(SnipRect {
            x: 0,
            y: 0,
            w: self.vw as i32,
            h: self.vh as i32,
        });
        if !clamped.is_valid() {
            return;
        }
        let Some((cw, ch, cropped)) = copy_dc_region_bgra(self.orig_dc, clamped) else {
            return;
        };

        let do_copy = self.cfg.snip_auto_copy || !self.cfg.snip_auto_save;
        let do_save = self.cfg.snip_auto_save;
        let mut committed = false;

        if do_copy {
            if let Ok(png_bytes) = encode_bgra_to_png_lossless(cw, ch, &cropped) {
                let dib = bgra_to_dib_bytes(cw, ch, &cropped);
                if copy_lossless_image_to_clipboard(&dib, &png_bytes) {
                    committed = true;
                }
            }
        }
        if do_save {
            let folder = self.cfg.effective_snip_folder();
            if save_lossless_png(&folder, cw, ch, &cropped).is_ok() {
                committed = true;
            }
        }

        if committed && self.cfg.custom_sound_master_volume > 0 {
            let vol = if self.cfg.custom_keybind_sounds_enabled {
                (self.cfg.custom_sound_clip_volume * self.cfg.custom_sound_master_volume) / 100
            } else {
                self.cfg.custom_sound_master_volume
            };
            let path = if self.cfg.custom_keybind_sounds_enabled {
                self.cfg.custom_sound_clip.as_str()
            } else {
                ""
            };
            play_sound_cue(SoundCueKind::Clip, path, vol);
            std::thread::sleep(std::time::Duration::from_millis(120));
        }

        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }

    fn handle_action(&mut self, hwnd: HWND, action: BtnAction) {
        match action {
            BtnAction::ModeRegion => {
                self.mode = SnipMode::Region;
                self.hover_target = None;
                self.rebuild_toolbar();
            }
            BtnAction::ModeWindow => {
                self.mode = SnipMode::Window;
                self.dragging_select = false;
                self.rebuild_toolbar();
            }
            BtnAction::ModeDisplay => {
                self.mode = SnipMode::Display;
                self.dragging_select = false;
                self.rebuild_toolbar();
            }
            BtnAction::Close => unsafe {
                let _ = DestroyWindow(hwnd);
            },
        }
    }

    fn intro_ease(&self) -> f32 {
        if self.intro_done {
            return 1.0;
        }
        let t = (self.intro_start.elapsed().as_secs_f32() / INTRO_DURATION_SECS).clamp(0.0, 1.0);
        1.0 - (1.0 - t).powi(3)
    }

    fn active_selection_rect(&self) -> Option<SnipRect> {
        if self.dragging_select {
            Some(SnipRect::from_points(
                self.drag_start.0,
                self.drag_start.1,
                self.drag_end.0,
                self.drag_end.1,
            ))
        } else {
            self.hover_target
        }
    }

    fn queue_dirty(&mut self, r: Option<RECT>) {
        let Some(nr) = r else {
            self.dirty_rect = Some(RECT {
                left: 0,
                top: 0,
                right: self.vw as i32,
                bottom: self.vh as i32,
            });
            return;
        };
        self.dirty_rect = Some(match self.dirty_rect {
            Some(pr) => RECT {
                left: pr.left.min(nr.left),
                top: pr.top.min(nr.top),
                right: pr.right.max(nr.right),
                bottom: pr.bottom.max(nr.bottom),
            },
            None => nr,
        });
    }

    fn paint(&mut self, hdc: HDC, paint_rc: RECT) {
        let ease = self.intro_ease();
        let pill_dy = ((1.0 - ease) * -12.0).round() as i32;
        let rx = paint_rc.left.max(0);
        let ry = paint_rc.top.max(0);
        let rw = (paint_rc.right.min(self.vw as i32) - rx).max(0);
        let rh = (paint_rc.bottom.min(self.vh as i32) - ry).max(0);
        if rw == 0 || rh == 0 {
            return;
        }
        unsafe {
            if ease < 0.999 {
                let _ = BitBlt(
                    self.back_dc,
                    rx,
                    ry,
                    rw,
                    rh,
                    self.orig_dc,
                    rx,
                    ry,
                    SRCCOPY,
                );
                let alpha = (140.0 * ease).round().clamp(0.0, 255.0) as u8;
                if alpha > 0 {
                    let bf = BLENDFUNCTION {
                        BlendOp: 0,
                        BlendFlags: 0,
                        SourceConstantAlpha: alpha,
                        AlphaFormat: 0,
                    };
                    let _ = AlphaBlend(
                        self.back_dc,
                        rx,
                        ry,
                        rw,
                        rh,
                        self.tint_dc,
                        0,
                        0,
                        1,
                        1,
                        bf,
                    );
                }
            } else {
                let _ = BitBlt(
                    self.back_dc,
                    rx,
                    ry,
                    rw,
                    rh,
                    self.dim_dc,
                    rx,
                    ry,
                    SRCCOPY,
                );
            }

            let active_rect = self.active_selection_rect();
            self.prev_active_rect = active_rect;

            if let Some(sel) = active_rect {
                if sel.is_valid() {
                    let _ = BitBlt(
                        self.back_dc,
                        sel.x,
                        sel.y,
                        sel.w,
                        sel.h,
                        self.orig_dc,
                        sel.x,
                        sel.y,
                        SRCCOPY,
                    );

                    // Crisp 2px accent border + corner brackets
                    let pen = CreatePen(PS_SOLID, 2, COLORREF(self.accent_bgr));
                    let old_p = SelectObject(self.back_dc, HGDIOBJ(pen.0));
                    let _ = MoveToEx(self.back_dc, sel.x, sel.y, None);
                    let _ = LineTo(self.back_dc, sel.x + sel.w, sel.y);
                    let _ = LineTo(self.back_dc, sel.x + sel.w, sel.y + sel.h);
                    let _ = LineTo(self.back_dc, sel.x, sel.y + sel.h);
                    let _ = LineTo(self.back_dc, sel.x, sel.y);
                    let _ = SelectObject(self.back_dc, old_p);
                    let _ = DeleteObject(HGDIOBJ(pen.0));

                    // Rounded W x H badge
                    let dim_text = format!("{} x {}", sel.w, sel.h);
                    let badge_y = if sel.y > 32 { sel.y - 28 } else { sel.y + 8 };
                    let badge_x = sel.x.max(4);
                    draw_round_rect(
                        self.back_dc,
                        badge_x,
                        badge_y,
                        badge_x + 88,
                        badge_y + 22,
                        10,
                        0x00171313,
                        0x00322E2E,
                    );
                    let _ = SetBkMode(self.back_dc, TRANSPARENT);
                    let _ = SetTextColor(self.back_dc, COLORREF(0x00F6F4F4));
                    let old_f = SelectObject(self.back_dc, HGDIOBJ(self.font.0));
                    let mut wide = to_wide_null(&dim_text);
                    let wlen = wide.len().saturating_sub(1);
                    let mut badge_r = RECT {
                        left: badge_x,
                        top: badge_y,
                        right: badge_x + 88,
                        bottom: badge_y + 22,
                    };
                    let _ = DrawTextW(
                        self.back_dc,
                        &mut wide[..wlen],
                        &mut badge_r,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                    let _ = SelectObject(self.back_dc, old_f);
                }
            }

            // Modern rounded floating pill toolbar
            draw_round_rect(
                self.back_dc,
                self.toolbar_rect.x,
                self.toolbar_rect.y + pill_dy,
                self.toolbar_rect.x + self.toolbar_rect.w,
                self.toolbar_rect.y + self.toolbar_rect.h + pill_dy,
                20,
                0x00171313,
                0x00322E2E,
            );

            let _ = SetBkMode(self.back_dc, TRANSPARENT);
            let old_f = SelectObject(self.back_dc, HGDIOBJ(self.font.0));
            let reading_order = if native_is_rtl() { DT_RTLREADING } else { DT_LEFT };
            for b in &self.buttons {
                let fill_col = if b.active {
                    self.accent_bgr
                } else if self.hovered_btn == Some(b.action) {
                    0x00262121
                } else {
                    0x00171313
                };
                let stroke_col = if b.active { self.accent_bgr } else { fill_col };
                draw_round_rect(
                    self.back_dc,
                    b.rect.x,
                    b.rect.y + pill_dy,
                    b.rect.x + b.rect.w,
                    b.rect.y + b.rect.h + pill_dy,
                    14,
                    fill_col,
                    stroke_col,
                );

                let text_col = if b.active {
                    contrasting_bgr(self.accent_bgr)
                } else if self.hovered_btn == Some(b.action) {
                    0x00F6F4F4
                } else {
                    0x00B4B0AC
                };
                let _ = SetTextColor(self.back_dc, COLORREF(text_col));
                let mut wide = to_wide_null(b.label);
                let wlen = wide.len().saturating_sub(1);
                let mut br = RECT {
                    left: b.rect.x,
                    top: b.rect.y + pill_dy,
                    right: b.rect.x + b.rect.w,
                    bottom: b.rect.y + b.rect.h + pill_dy,
                };
                let _ = DrawTextW(
                    self.back_dc,
                    &mut wide[..wlen],
                    &mut br,
                    DT_CENTER | reading_order | DT_VCENTER | DT_SINGLELINE,
                );
            }
            let _ = SelectObject(self.back_dc, old_f);

            let _ = BitBlt(
                hdc,
                rx,
                ry,
                rw,
                rh,
                self.back_dc,
                rx,
                ry,
                SRCCOPY,
            );
        }
    }
}

impl Drop for SnipApp {
    fn drop(&mut self) {
        unsafe {
            if !self.orig_bmp.0.is_null() {
                let _ = DeleteObject(self.orig_bmp);
            }
            if !self.orig_dc.0.is_null() {
                let _ = DeleteDC(self.orig_dc);
            }
            if !self.dim_bmp.0.is_null() {
                let _ = DeleteObject(self.dim_bmp);
            }
            if !self.dim_dc.0.is_null() {
                let _ = DeleteDC(self.dim_dc);
            }
            if !self.tint_bmp.0.is_null() {
                let _ = DeleteObject(self.tint_bmp);
            }
            if !self.tint_dc.0.is_null() {
                let _ = DeleteDC(self.tint_dc);
            }
            if !self.back_bmp.0.is_null() {
                let _ = DeleteObject(self.back_bmp);
            }
            if !self.back_dc.0.is_null() {
                let _ = DeleteDC(self.back_dc);
            }
            if !self.font.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(self.font.0));
            }
        }
    }
}

unsafe fn draw_round_rect(
    hdc: HDC,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    radius: i32,
    fill_bgr: u32,
    stroke_bgr: u32,
) {
    let brush = CreateSolidBrush(COLORREF(fill_bgr));
    let pen = CreatePen(PS_SOLID, 1, COLORREF(stroke_bgr));
    let old_b = SelectObject(hdc, HGDIOBJ(brush.0));
    let old_p = SelectObject(hdc, HGDIOBJ(pen.0));
    let _ = RoundRect(hdc, left, top, right, bottom, radius, radius);
    let _ = SelectObject(hdc, old_b);
    let _ = SelectObject(hdc, old_p);
    let _ = DeleteObject(HGDIOBJ(brush.0));
    let _ = DeleteObject(HGDIOBJ(pen.0));
}

fn contrasting_bgr(bgr: u32) -> u32 {
    let b = (bgr >> 16) & 0xFF;
    let g = (bgr >> 8) & 0xFF;
    let r = bgr & 0xFF;
    let lum = (r * 299 + g * 587 + b * 114) / 1000;
    if lum > 175 {
        0x00161210
    } else {
        0x00FFFFFF
    }
}

fn create_32bpp_dib(dc: HDC, vw: u32, vh: u32) -> Option<HBITMAP> {
    unsafe {
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = vw as i32;
        bi.bmiHeader.biHeight = -(vh as i32);
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB.0;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, None, 0)
            .ok()
            .filter(|b| !b.0.is_null())
    }
}

fn capture_virtual_screen_ddb(vx: i32, vy: i32, vw: u32, vh: u32) -> Option<(HDC, HGDIOBJ)> {
    unsafe {
        let screen_dc = GetDC(HWND::default());
        if screen_dc.0.is_null() {
            rewind::log::error("snip", "GetDC(NULL) returned null");
            return None;
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.0.is_null() {
            let err = windows::Win32::Foundation::GetLastError().0;
            let _ = ReleaseDC(HWND::default(), screen_dc);
            rewind::log::error("snip", &format!("CreateCompatibleDC failed: err={err}"));
            return None;
        }
        let mut bmp = CreateCompatibleBitmap(screen_dc, vw as i32, vh as i32);
        if bmp.0.is_null() {
            let err = windows::Win32::Foundation::GetLastError().0;
            rewind::log::warn(
                "snip",
                &format!("CreateCompatibleBitmap({vw}x{vh}) failed (err={err}); falling back to DIBSection"),
            );
            bmp = create_32bpp_dib(screen_dc, vw, vh).unwrap_or_default();
        }
        if bmp.0.is_null() {
            let err = windows::Win32::Foundation::GetLastError().0;
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(HWND::default(), screen_dc);
            rewind::log::error("snip", &format!("capture bitmap allocation failed: err={err}"));
            return None;
        }
        let _ = SelectObject(mem_dc, HGDIOBJ(bmp.0));
        if BitBlt(
            mem_dc,
            0,
            0,
            vw as i32,
            vh as i32,
            screen_dc,
            vx,
            vy,
            SRCCOPY | CAPTUREBLT,
        )
        .is_err()
        {
            let err = windows::Win32::Foundation::GetLastError().0;
            rewind::log::warn("snip", &format!("BitBlt virtual screen failed: err={err}"));
        }
        let _ = ReleaseDC(HWND::default(), screen_dc);
        Some((mem_dc, HGDIOBJ(bmp.0)))
    }
}

fn create_dimmed_ddb(orig_dc: HDC, tint_dc: HDC, vw: u32, vh: u32) -> Option<(HDC, HGDIOBJ)> {
    let (mem_dc, bmp) = create_screen_ddb(vw, vh)?;
    unsafe {
        let _ = BitBlt(mem_dc, 0, 0, vw as i32, vh as i32, orig_dc, 0, 0, SRCCOPY);
        let bf = BLENDFUNCTION {
            BlendOp: 0,
            BlendFlags: 0,
            SourceConstantAlpha: 140,
            AlphaFormat: 0,
        };
        let _ = AlphaBlend(
            mem_dc,
            0,
            0,
            vw as i32,
            vh as i32,
            tint_dc,
            0,
            0,
            1,
            1,
            bf,
        );
    }
    Some((mem_dc, bmp))
}

fn create_screen_ddb(vw: u32, vh: u32) -> Option<(HDC, HGDIOBJ)> {
    unsafe {
        let screen_dc = GetDC(HWND::default());
        if screen_dc.0.is_null() {
            rewind::log::error("snip", "create_screen_ddb: GetDC(NULL) returned null");
            return None;
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.0.is_null() {
            let err = windows::Win32::Foundation::GetLastError().0;
            let _ = ReleaseDC(HWND::default(), screen_dc);
            rewind::log::error("snip", &format!("create_screen_ddb: CreateCompatibleDC failed: err={err}"));
            return None;
        }
        let mut bmp = CreateCompatibleBitmap(screen_dc, vw as i32, vh as i32);
        if bmp.0.is_null() {
            bmp = create_32bpp_dib(screen_dc, vw, vh).unwrap_or_default();
        }
        let _ = ReleaseDC(HWND::default(), screen_dc);
        if bmp.0.is_null() {
            let err = windows::Win32::Foundation::GetLastError().0;
            let _ = DeleteDC(mem_dc);
            rewind::log::error("snip", &format!("create_screen_ddb({vw}x{vh}) failed: err={err}"));
            return None;
        }
        let _ = SelectObject(mem_dc, HGDIOBJ(bmp.0));
        Some((mem_dc, HGDIOBJ(bmp.0)))
    }
}

fn create_1x1_black_dib() -> Option<(HDC, HGDIOBJ)> {
    unsafe {
        let mem_dc = CreateCompatibleDC(HDC::default());
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 1,
                biHeight: -1,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = null_mut();
        let Ok(bmp) = CreateDIBSection(HDC::default(), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(mem_dc);
            return None;
        };
        let _ = SelectObject(mem_dc, HGDIOBJ(bmp.0));
        if !bits.is_null() {
            std::ptr::write_bytes(bits as *mut u8, 0, 4);
            *((bits as *mut u8).add(3)) = 255;
        }
        Some((mem_dc, HGDIOBJ(bmp.0)))
    }
}

fn copy_dc_region_bgra(src_dc: HDC, rect: SnipRect) -> Option<(u32, u32, Vec<u8>)> {
    let cw = rect.w as u32;
    let ch = rect.h as u32;
    let byte_len = (cw as usize).checked_mul(ch as usize)?.checked_mul(4)?;
    unsafe {
        let mem_dc = CreateCompatibleDC(src_dc);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: cw as i32,
                biHeight: -(ch as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = null_mut();
        let Ok(bmp) = CreateDIBSection(src_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mem_dc);
            return None;
        };
        let old = SelectObject(mem_dc, HGDIOBJ(bmp.0));
        let _ = BitBlt(mem_dc, 0, 0, cw as i32, ch as i32, src_dc, rect.x, rect.y, SRCCOPY);
        let mut buf = vec![0_u8; byte_len];
        if !bits.is_null() {
            std::ptr::copy_nonoverlapping(bits as *const u8, buf.as_mut_ptr(), byte_len);
        }
        for px in buf.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        let _ = SelectObject(mem_dc, old);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(mem_dc);
        Some((cw, ch, buf))
    }
}

fn enumerate_monitors(vx: i32, vy: i32) -> Vec<SnipRect> {
    unsafe extern "system" fn cb(
        hmon: windows::Win32::Graphics::Gdi::HMONITOR,
        _hdc: HDC,
        _rc: *mut RECT,
        lparam: LPARAM,
    ) -> windows::Win32::Foundation::BOOL {
        let (vx, vy, out) = &mut *(lparam.0 as *mut (i32, i32, Vec<SnipRect>));
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if windows::Win32::Graphics::Gdi::GetMonitorInfoW(hmon, &mut mi).as_bool() {
            let r = mi.rcMonitor;
            out.push(SnipRect {
                x: r.left - *vx,
                y: r.top - *vy,
                w: r.right - r.left,
                h: r.bottom - r.top,
            });
        }
        true.into()
    }
    let mut state = (vx, vy, Vec::new());
    unsafe {
        let _ = EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(cb),
            LPARAM(&mut state as *mut _ as isize),
        );
    }
    state.2
}

fn enumerate_visible_windows(vx: i32, vy: i32, vw: i32, vh: i32) -> Vec<SnipRect> {
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> windows::Win32::Foundation::BOOL {
        let (vx, vy, bounds, out) = &mut *(lparam.0 as *mut (i32, i32, SnipRect, Vec<SnipRect>));
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return true.into();
        }
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
            return true.into();
        }
        let mut cloaked: u32 = 0;
        let hr = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut _ as *mut std::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        );
        if hr == 0 && cloaked != 0 {
            return true.into();
        }
        let mut rect = RECT::default();
        let hr_rect = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut _ as *mut std::ffi::c_void,
            std::mem::size_of::<RECT>() as u32,
        );
        if hr_rect != 0 {
            return true.into();
        }
        let r = SnipRect {
            x: rect.left - *vx,
            y: rect.top - *vy,
            w: rect.right - rect.left,
            h: rect.bottom - rect.top,
        }
        .clamp_to(*bounds);
        if r.w >= 24 && r.h >= 24 && !(r.w == bounds.w && r.h == bounds.h) {
            out.push(r);
        }
        true.into()
    }
    let bounds = SnipRect { x: 0, y: 0, w: vw, h: vh };
    let mut state = (vx, vy, bounds, Vec::new());
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut state as *mut _ as isize));
    }
    state.3
}

thread_local! {
    static APP_CELL: RefCell<Option<SnipApp>> = const { RefCell::new(None) };
}

fn selection_dirty_bounds(r: SnipRect) -> RECT {
    RECT {
        left: r.x - 8,
        top: r.y - 36,
        right: r.x + r.w + 96,
        bottom: r.y + r.h + 16,
    }
}

fn invalidate(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(hwnd, None, false);
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_TIMER => {
            if wparam.0 == TIMER_INTRO {
                let mut done = false;
                APP_CELL.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        if app.intro_start.elapsed().as_secs_f32() >= INTRO_DURATION_SECS {
                            app.intro_done = true;
                            done = true;
                        }
                        app.queue_dirty(None);
                    }
                });
                if done {
                    let _ = KillTimer(hwnd, TIMER_INTRO);
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            APP_CELL.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.paint(hdc, ps.rcPaint);
                }
            });
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut over_toolbar = false;
            APP_CELL.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    over_toolbar = app.toolbar_rect.contains(x, y);
                    let prev_hov = app.hovered_btn;
                    app.hovered_btn = app
                        .buttons
                        .iter()
                        .find(|b| b.rect.contains(x, y))
                        .map(|b| b.action);

                    if app.dragging_select {
                        app.drag_end = (x, y);
                        let prev = app.prev_active_rect.map(selection_dirty_bounds);
                        let cur = app.active_selection_rect().map(selection_dirty_bounds);
                        if let Some(p) = prev {
                            app.queue_dirty(Some(p));
                        }
                        if let Some(c) = cur {
                            app.queue_dirty(Some(c));
                        }
                        if prev.is_none() && cur.is_none() {
                            app.queue_dirty(None);
                        }
                    } else if !over_toolbar {
                        let old_target = app.hover_target;
                        match app.mode {
                            SnipMode::Window => {
                                app.hover_target =
                                    app.windows.iter().copied().find(|w| w.contains(x, y));
                            }
                            SnipMode::Display => {
                                app.hover_target =
                                    app.monitors.iter().copied().find(|m| m.contains(x, y));
                            }
                            SnipMode::Region => {
                                app.hover_target = None;
                            }
                        }
                        if old_target != app.hover_target || prev_hov != app.hovered_btn {
                            if let Some(o) = old_target {
                                app.queue_dirty(Some(selection_dirty_bounds(o)));
                            }
                            if let Some(n) = app.hover_target {
                                app.queue_dirty(Some(selection_dirty_bounds(n)));
                            }
                            if prev_hov != app.hovered_btn {
                                app.queue_dirty(Some(selection_dirty_bounds(app.toolbar_rect)));
                            }
                        }
                    } else if prev_hov != app.hovered_btn {
                        app.queue_dirty(Some(selection_dirty_bounds(app.toolbar_rect)));
                    }
                }
            });
            let cur_id = if over_toolbar { IDC_ARROW } else { IDC_CROSS };
            if let Ok(cur) = LoadCursorW(None, cur_id) {
                let _ = SetCursor(cur);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut clicked_action = None;
            let mut quick_commit = None;
            APP_CELL.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    if app.toolbar_rect.contains(x, y) {
                        if let Some(btn) = app.buttons.iter().find(|b| b.rect.contains(x, y)) {
                            clicked_action = Some(btn.action);
                        }
                        return;
                    }
                    match app.mode {
                        SnipMode::Region => {
                            if !app.intro_done {
                                app.intro_done = true;
                                let _ = KillTimer(hwnd, TIMER_INTRO);
                            }
                            app.dragging_select = true;
                            app.drag_start = (x, y);
                            app.drag_end = (x, y);
                            let _ = SetCapture(hwnd);
                        }
                        SnipMode::Window => {
                            quick_commit = app.windows.iter().copied().find(|w| w.contains(x, y));
                        }
                        SnipMode::Display => {
                            quick_commit = app.monitors.iter().copied().find(|m| m.contains(x, y));
                        }
                    }
                }
            });
            if let Some(action) = clicked_action {
                APP_CELL.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        app.handle_action(hwnd, action);
                    }
                });
            } else if let Some(target) = quick_commit {
                APP_CELL.with(|cell| {
                    if let Some(app) = cell.borrow().as_ref() {
                        app.commit(hwnd, target);
                    }
                });
            }
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let _ = ReleaseCapture();
            let mut commit_rect = None;
            APP_CELL.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    if app.dragging_select {
                        app.dragging_select = false;
                        app.drag_end = (x, y);
                        let rect = SnipRect::from_points(
                            app.drag_start.0,
                            app.drag_start.1,
                            app.drag_end.0,
                            app.drag_end.1,
                        );
                        if rect.is_valid() {
                            commit_rect = Some(rect);
                        }
                    }
                }
            });
            if let Some(rect) = commit_rect {
                APP_CELL.with(|cell| {
                    if let Some(app) = cell.borrow().as_ref() {
                        app.commit(hwnd, rect);
                    }
                });
            }
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    rewind::win_ffi::harden_dll_search_order();
    enable_per_monitor_dpi_awareness();

    let mutex_name = to_wide_null("Local\\RewindSnipOverlayActive");
    let mutex_h = unsafe {
        match CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr())) {
            Ok(h) => {
                if windows::Win32::Foundation::GetLastError() == ERROR_ALREADY_EXISTS {
                    rewind::log::info("snip", "snip overlay already active; exiting");
                    let _ = CloseHandle(h);
                    return;
                }
                Some(h)
            }
            Err(e) => {
                rewind::log::warn("snip", &format!("CreateMutexW failed: {e}; continuing"));
                None
            }
        }
    };

    let cfg = AppConfig::load_from_dir(&AppConfig::app_data_dir());
    set_native_lang(cfg.language);
    let Some(app) = SnipApp::new(cfg) else {
        rewind::log::error("snip", "SnipApp::new failed; aborting overlay startup");
        if let Some(h) = mutex_h {
            unsafe {
                let _ = CloseHandle(h);
            }
        }
        return;
    };

    let vx = app.vx;
    let vy = app.vy;
    let vw = app.vw as i32;
    let vh = app.vh as i32;
    APP_CELL.with(|cell| {
        *cell.borrow_mut() = Some(app);
    });

    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let cls_name = to_wide_null("RewindSnipOverlayClass");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_CROSS).ok().unwrap_or_default(),
            lpszClassName: PCWSTR(cls_name.as_ptr()),
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            let err = windows::Win32::Foundation::GetLastError().0;
            rewind::log::warn("snip", &format!("RegisterClassExW returned 0 (err={err})"));
        }

        let title = to_wide_null("Rewind Snip");
        let hwnd = match CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(cls_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP | WS_VISIBLE,
            vx,
            vy,
            vw,
            vh,
            None,
            None,
            hinst,
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                rewind::log::error("snip", &format!("CreateWindowExW failed: {e}"));
                APP_CELL.with(|cell| {
                    *cell.borrow_mut() = None;
                });
                if let Some(h) = mutex_h {
                    let _ = CloseHandle(h);
                }
                return;
            }
        };

        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            vx,
            vy,
            vw,
            vh,
            SWP_SHOWWINDOW,
        );
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetTimer(hwnd, TIMER_INTRO, 8, None);
        rewind::win_ffi::trim_working_set();

        let mut msg = MSG::default();
        'msg_loop: loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'msg_loop;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let pending_dirty = APP_CELL.with(|cell| {
                cell.borrow_mut()
                    .as_mut()
                    .and_then(|app| app.dirty_rect.take())
            });
            if let Some(rc) = pending_dirty {
                let _ = DwmFlush();
                let _ = InvalidateRect(hwnd, Some(&rc), false);
                let _ = UpdateWindow(hwnd);
            } else {
                let _ = WaitMessage();
            }
        }
    }

    APP_CELL.with(|cell| {
        *cell.borrow_mut() = None;
    });
    if let Some(h) = mutex_h {
        unsafe {
            let _ = CloseHandle(h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rewind::config::AppLanguage;

    #[test]
    fn toolbar_buttons_fit_their_labels_in_every_language() {
        let font = toolbar_font();
        let english = toolbar_layout(font, false);
        assert_eq!(english, (276, [(6, 72), (82, 74), (160, 72), (240, 34)]));
        for lang in AppLanguage::ALL {
            set_native_lang(lang);
            let (bar_w, mut places) = toolbar_layout(font, native_is_rtl());
            for ((label, ..), (_, w)) in TOOLBAR.iter().zip(places) {
                assert!(label_width(font, native(label)) + 20 <= w, "{lang:?} {label}");
            }
            places.sort();
            assert_eq!(places[0].0 + bar_w - places[3].0 - places[3].1, 8, "{lang:?}");
            assert!(places.windows(2).all(|p| p[0].0 + p[0].1 < p[1].0), "{lang:?}");
        }
        set_native_lang(AppLanguage::English);
        unsafe {
            let _ = DeleteObject(HGDIOBJ(font.0));
        }
    }
}
