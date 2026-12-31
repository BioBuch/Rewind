use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::ApplicationModel::{StartupTask, StartupTaskState};
use windows::Win32::Foundation::{
    CloseHandle, BOOL, FALSE, HANDLE, HWND, LPARAM, POINT, RECT, TRUE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, GetMonitorInfoW, MonitorFromWindow, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::Storage::FileSystem::{
    GetFileAttributesW, SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_FLAGS_AND_ATTRIBUTES,
    INVALID_FILE_ATTRIBUTES,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{
    CreateWaitableTimerExW, SetWaitableTimer, WaitForSingleObject,
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyNameTextW, MapVirtualKeyW, VkKeyScanW, MAPVK_VK_TO_VSC, MOD_ALT,
    MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, VK_ADD, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_DECIMAL,
    VK_DELETE, VK_DIVIDE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F10, VK_F11, VK_F12, VK_F13,
    VK_F14, VK_F15, VK_F16, VK_F17, VK_F18, VK_F19, VK_F2, VK_F20, VK_F21, VK_F22, VK_F23,
    VK_F24, VK_F3, VK_F4, VK_F5, VK_F6, VK_F7, VK_F8, VK_F9, VK_HOME, VK_INSERT, VK_LEFT,
    VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_MBUTTON, VK_MENU, VK_MULTIPLY, VK_NEXT, VK_NUMLOCK, VK_NUMPAD0, VK_NUMPAD1, VK_NUMPAD2, VK_NUMPAD3,
    VK_NUMPAD4, VK_NUMPAD5, VK_NUMPAD6, VK_NUMPAD7, VK_NUMPAD8, VK_NUMPAD9, VK_OEM_1, VK_OEM_102,
    VK_OEM_2, VK_OEM_3, VK_OEM_4, VK_OEM_5, VK_OEM_6, VK_OEM_7, VK_OEM_8, VK_OEM_COMMA,
    VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS, VK_PAUSE, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SCROLL,
    VK_SHIFT, VK_SNAPSHOT, VK_SPACE, VK_SUBTRACT, VK_TAB, VK_UP, VK_XBUTTON1,
    VK_XBUTTON2,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, FileSaveDialog, IFileOpenDialog, IFileSaveDialog, ILFree, SHFileOperationW,
    SHOpenFolderAndSelectItems, SHParseDisplayName, DROPFILES, FOF_ALLOWUNDO, FOF_NOCONFIRMATION,
    FOF_NOERRORUI, FOF_SILENT, FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FOS_PICKFOLDERS,
    FO_DELETE, SHFILEOPSTRUCTW, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetWindowRect, IsIconic, IsZoomed, SetWindowPos, ShowWindow, SystemParametersInfoW,
    HWND_NOTOPMOST, HWND_TOP, SPI_GETCLIENTAREAANIMATION, SWP_FRAMECHANGED, SWP_NOOWNERZORDER,
    SWP_SHOWWINDOW, SW_RESTORE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

pub fn to_wide_null(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub fn verbatim_path(path: &Path) -> std::path::PathBuf {
    let raw = path.to_string_lossy();
    if raw.starts_with(r"\\?\") || !path.is_absolute() || raw.len() < 240 {
        return path.to_path_buf();
    }
    if let Some(unc) = raw.strip_prefix(r"\\") {
        std::path::PathBuf::from(format!(r"\\?\UNC\{unc}"))
    } else {
        std::path::PathBuf::from(format!(r"\\?\{raw}"))
    }
}

pub fn from_wide_slice(slice: &[u16]) -> String {
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..end])
}

pub fn qpc_now_100ns() -> i64 {
    static FREQ: OnceLock<i64> = OnceLock::new();
    let freq = *FREQ.get_or_init(|| {
        let mut f = 0_i64;
        unsafe {
            let _ = QueryPerformanceFrequency(&mut f);
        }
        f.max(1)
    });
    let mut counter = 0_i64;
    unsafe {
        let _ = QueryPerformanceCounter(&mut counter);
    }
    ((counter as i128 * 10_000_000_i128) / freq as i128) as i64
}

pub fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[repr(C)]
struct ProcessMemoryCounters {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> isize;
    fn K32GetProcessMemoryInfo(
        process: isize,
        ppsmemcounters: *mut ProcessMemoryCounters,
        cb: u32,
    ) -> i32;
    fn SetProcessWorkingSetSize(
        process: isize,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
    ) -> i32;
}

pub fn trim_working_set() {
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessMemoryStats {
    pub working_set_mb: f32,
    pub commit_mb: f32,
}

pub fn current_process_memory_stats() -> ProcessMemoryStats {
    let mut pmc = ProcessMemoryCounters {
        cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
        page_fault_count: 0,
        peak_working_set_size: 0,
        working_set_size: 0,
        quota_peak_paged_pool_usage: 0,
        quota_paged_pool_usage: 0,
        quota_peak_non_paged_pool_usage: 0,
        quota_non_paged_pool_usage: 0,
        pagefile_usage: 0,
        peak_pagefile_usage: 0,
    };
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) };
    if ok != 0 {
        ProcessMemoryStats {
            working_set_mb: pmc.working_set_size as f32 / (1024.0 * 1024.0),
            commit_mb: pmc.pagefile_usage as f32 / (1024.0 * 1024.0),
        }
    } else {
        ProcessMemoryStats::default()
    }
}

pub fn current_process_ram_mb() -> f32 {
    current_process_memory_stats().working_set_mb
}

#[derive(Clone, Copy)]
enum DialogFilter {
    None,
    Exe,
    Audio,
    ThemeBundle,
}

fn pick_path_dialog(
    pick_folder: bool,
    title_str: &str,
    filter: DialogFilter,
) -> Option<String> {
    use crate::i18n::native;
    unsafe {
        let init_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let did_init = init_hr.is_ok();

        let result = (|| -> windows::core::Result<String> {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)?;
            let mut opts = dialog.GetOptions()? | FOS_FORCEFILESYSTEM;
            if pick_folder {
                opts |= FOS_PICKFOLDERS;
            }
            dialog.SetOptions(opts)?;
            if !pick_folder {
                let pair = match filter {
                    DialogFilter::Exe => Some((native("Executable Files (*.exe)"), "*.exe")),
                    DialogFilter::Audio => Some((native("Audio Files (*.wav;*.mp3;*.ogg;*.flac)"), "*.wav;*.mp3;*.ogg;*.flac")),
                    DialogFilter::ThemeBundle => Some((native("Rewind Theme (*.rewindtheme)"), "*.rewindtheme")),
                    DialogFilter::None => None,
                };
                if let Some((label, pat)) = pair {
                    let n1 = to_wide_null(label);
                    let p1 = to_wide_null(pat);
                    let n2 = to_wide_null(native("All Files (*.*)"));
                    let p2 = to_wide_null("*.*");
                    let specs = [
                        COMDLG_FILTERSPEC {
                            pszName: PCWSTR(n1.as_ptr()),
                            pszSpec: PCWSTR(p1.as_ptr()),
                        },
                        COMDLG_FILTERSPEC {
                            pszName: PCWSTR(n2.as_ptr()),
                            pszSpec: PCWSTR(p2.as_ptr()),
                        },
                    ];
                    let _ = dialog.SetFileTypes(&specs);
                    let _ = dialog.SetFileTypeIndex(1);
                }
            }
            let title = to_wide_null(native(title_str));
            dialog.SetTitle(PCWSTR(title.as_ptr()))?;
            dialog.Show(HWND(std::ptr::null_mut()))?;
            let item = dialog.GetResult()?;
            let pwstr: PWSTR = item.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = pwstr.to_string().unwrap_or_default();
            CoTaskMemFree(Some(pwstr.0 as *const _));
            Ok(path)
        })();

        if did_init {
            CoUninitialize();
        }
        result.ok().filter(|p| !p.is_empty())
    }
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: isize,
        dwattribute: u32,
        pvattribute: *const u32,
        cbattribute: u32,
    ) -> i32;
}

struct ThreadWndSearch {
    best: isize,
    best_area: i64,
}

unsafe extern "system" fn enum_thread_wnd_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindow, GetWindowLongW, GetWindowTextW, IsWindowVisible, GWL_EXSTYLE, GW_OWNER,
        WS_EX_TOOLWINDOW,
    };
    if !IsWindowVisible(hwnd).as_bool() {
        return TRUE;
    }
    if GetWindow(hwnd, GW_OWNER).is_ok() {
        return TRUE;
    }
    if ((GetWindowLongW(hwnd, GWL_EXSTYLE) as u32) & WS_EX_TOOLWINDOW.0) != 0 {
        return TRUE;
    }
    let state = &mut *(lparam.0 as *mut ThreadWndSearch);
    let mut buf = [0_u16; 64];
    let len = GetWindowTextW(hwnd, &mut buf);
    if len > 0 && String::from_utf16_lossy(&buf[..len as usize]) == "Rewind" {
        state.best = hwnd.0 as isize;
        return FALSE;
    }
    let mut cr = RECT::default();
    let area = if GetClientRect(hwnd, &mut cr).is_ok() {
        (cr.right - cr.left).max(0) as i64 * (cr.bottom - cr.top).max(0) as i64
    } else {
        0
    };
    if state.best == 0 || area > state.best_area {
        state.best = hwnd.0 as isize;
        state.best_area = area;
    }
    TRUE
}

fn find_own_main_hwnd() -> Option<HWND> {
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::EnumThreadWindows;

    unsafe {
        let mut search = ThreadWndSearch {
            best: 0,
            best_area: -1,
        };
        let _ = EnumThreadWindows(
            GetCurrentThreadId(),
            Some(enum_thread_wnd_cb),
            LPARAM(&mut search as *mut ThreadWndSearch as isize),
        );
        if search.best != 0 {
            Some(HWND(search.best as *mut _))
        } else {
            None
        }
    }
}

pub fn apply_win11_rounded_corners_to_active_window() -> bool {
    unsafe {
        let Some(hwnd) = find_own_main_hwnd() else {
            return false;
        };
        let pref: u32 = 2;
        DwmSetWindowAttribute(hwnd.0 as isize, 33, &pref, 4) == 0
    }
}

static LAST_WIN_HICON_SMALL: AtomicIsize = AtomicIsize::new(0);
static LAST_WIN_HICON_BIG: AtomicIsize = AtomicIsize::new(0);

pub fn create_hicon_from_rgba(
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, ICONINFO};

    let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    if rgba.len() < expected || width == 0 || height == 0 {
        return None;
    }

    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(hbm_color) = CreateDIBSection(HDC::default(), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            return None;
        };
        if bits.is_null() {
            let _ = DeleteObject(HGDIOBJ(hbm_color.0));
            return None;
        }

        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, expected);
        for (src_px, dst_px) in rgba[..expected]
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dst.as_chunks_mut::<4>().0)
        {
            dst_px[0] = src_px[2];
            dst_px[1] = src_px[1];
            dst_px[2] = src_px[0];
            dst_px[3] = src_px[3];
        }

        let mask_stride = (width as usize).div_ceil(16) * 2;
        let mask = vec![0_u8; mask_stride * height as usize];
        let hbm_mask = CreateBitmap(
            width as i32,
            height as i32,
            1,
            1,
            Some(mask.as_ptr().cast()),
        );
        if hbm_mask.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(hbm_color.0));
            return None;
        }

        let info = ICONINFO {
            fIcon: TRUE,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let icon = CreateIconIndirect(&info).ok();
        let _ = DeleteObject(HGDIOBJ(hbm_color.0));
        let _ = DeleteObject(HGDIOBJ(hbm_mask.0));
        icon
    }
}

pub fn destroy_hicon(icon: windows::Win32::UI::WindowsAndMessaging::HICON) {
    if !icon.is_invalid() {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(icon);
        }
    }
}

pub fn set_active_window_icons_rgba(
    small_rgba: &[u8],
    small_sz: u32,
    big_rgba: &[u8],
    big_sz: u32,
) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, SetClassLongPtrW, GCLP_HICON, GCLP_HICONSM, ICON_BIG, ICON_SMALL, WM_SETICON,
    };

    unsafe {
        let Some(hwnd) = find_own_main_hwnd() else {
            return false;
        };
        let Some(small_icon) = create_hicon_from_rgba(small_rgba, small_sz, small_sz) else {
            return false;
        };
        let Some(big_icon) = create_hicon_from_rgba(big_rgba, big_sz, big_sz) else {
            destroy_hicon(small_icon);
            return false;
        };
        let _ = SetClassLongPtrW(hwnd, GCLP_HICONSM, small_icon.0 as isize);
        let _ = SetClassLongPtrW(hwnd, GCLP_HICON, big_icon.0 as isize);
        let _ = SendMessageW(
            hwnd,
            WM_SETICON,
            WPARAM(ICON_SMALL as usize),
            LPARAM(small_icon.0 as isize),
        );
        let _ = SendMessageW(
            hwnd,
            WM_SETICON,
            WPARAM(ICON_BIG as usize),
            LPARAM(big_icon.0 as isize),
        );
        let prev_small = LAST_WIN_HICON_SMALL.swap(small_icon.0 as isize, Ordering::AcqRel);
        if prev_small != 0 {
            destroy_hicon(windows::Win32::UI::WindowsAndMessaging::HICON(prev_small as *mut _));
        }
        let prev_big = LAST_WIN_HICON_BIG.swap(big_icon.0 as isize, Ordering::AcqRel);
        if prev_big != 0 {
            destroy_hicon(windows::Win32::UI::WindowsAndMessaging::HICON(prev_big as *mut _));
        }
        true
    }
}

pub fn pick_folder_dialog(_initial_dir: &str) -> Option<String> {
    pick_path_dialog(true, "Select Rewind Clips Folder", DialogFilter::None)
}

pub fn pick_export_folder_dialog() -> Option<String> {
    pick_path_dialog(true, "Export Selected Clips To Folder", DialogFilter::None)
}

pub fn pick_install_folder_dialog() -> Option<String> {
    pick_path_dialog(true, "Select Rewind Install Folder", DialogFilter::None)
}

pub fn pick_image_file_dialog() -> Option<String> {
    pick_path_dialog(false, "Select Background Image (PNG / JPG)", DialogFilter::None)
}

pub fn pick_exe_file_dialog() -> Option<String> {
    pick_path_dialog(false, "Select Game Executable (.exe)", DialogFilter::Exe)
}

pub fn pick_audio_file_dialog() -> Option<String> {
    pick_path_dialog(false, "Select Custom Keybind Sound", DialogFilter::Audio)
}

pub fn pick_theme_bundle_dialog() -> Option<String> {
    pick_path_dialog(false, "Import Rewind Theme", DialogFilter::ThemeBundle)
}

pub fn save_theme_bundle_dialog() -> Option<String> {
    use crate::i18n::native;
    unsafe {
        let init_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let did_init = init_hr.is_ok();
        let result = (|| -> windows::core::Result<String> {
            let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_ALL)?;
            let opts = dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT;
            dialog.SetOptions(opts)?;
            let n1 = to_wide_null(native("Rewind Theme (*.rewindtheme)"));
            let p1 = to_wide_null("*.rewindtheme");
            let specs = [COMDLG_FILTERSPEC {
                pszName: PCWSTR(n1.as_ptr()),
                pszSpec: PCWSTR(p1.as_ptr()),
            }];
            let _ = dialog.SetFileTypes(&specs);
            let _ = dialog.SetFileTypeIndex(1);
            let ext = to_wide_null("rewindtheme");
            let _ = dialog.SetDefaultExtension(PCWSTR(ext.as_ptr()));
            let default_name = to_wide_null("RewindTheme.rewindtheme");
            let _ = dialog.SetFileName(PCWSTR(default_name.as_ptr()));
            let title = to_wide_null(native("Export Rewind Theme"));
            dialog.SetTitle(PCWSTR(title.as_ptr()))?;
            dialog.Show(HWND(std::ptr::null_mut()))?;
            let item = dialog.GetResult()?;
            let pwstr: PWSTR = item.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = pwstr.to_string().unwrap_or_default();
            CoTaskMemFree(Some(pwstr.0 as *const _));
            Ok(path)
        })();
        if did_init {
            CoUninitialize();
        }
        result.ok().filter(|p| !p.is_empty())
    }
}

pub fn reveal_in_explorer(file_path: &str) -> bool {
    let p = Path::new(file_path);
    let v_p = verbatim_path(p);
    let plain = file_path
        .strip_prefix(r"\\?\UNC\")
        .map(|s| format!(r"\\{s}"))
        .or_else(|| file_path.strip_prefix(r"\\?\").map(str::to_owned))
        .unwrap_or_else(|| file_path.to_owned());
    if v_p.exists() {
        let wide = to_wide_null(&plain);
        let shell_ok = unsafe {
            let hr_com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let mut pidl = std::ptr::null_mut();
            let mut ok = false;
            if SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl, 0, None).is_ok()
                && !pidl.is_null()
            {
                ok = SHOpenFolderAndSelectItems(pidl, None, 0).is_ok();
                ILFree(Some(pidl));
            }
            if hr_com.is_ok() {
                CoUninitialize();
            }
            ok
        };
        if shell_ok {
            return true;
        }
        let arg = format!("/select,\"{plain}\"");
        Command::new("explorer.exe").raw_arg_compat(&arg).spawn().is_ok()
    } else if let Some(parent) = p.parent() {
        let v_parent = verbatim_path(parent);
        if v_parent.exists() {
            let plain_parent = Path::new(&plain)
                .parent()
                .map(|pp| pp.to_string_lossy().into_owned())
                .unwrap_or(plain);
            Command::new("explorer.exe").arg(plain_parent).spawn().is_ok()
        } else {
            false
        }
    } else {
        false
    }
}

trait CommandRawExt {
    fn raw_arg_compat(&mut self, raw: &str) -> &mut Self;
}

impl CommandRawExt for Command {
    fn raw_arg_compat(&mut self, raw: &str) -> &mut Self {
        use std::os::windows::process::CommandExt;
        self.raw_arg(raw)
    }
}

pub fn parse_hotkey_combo(combo: &str) -> Option<(u32, u32)> {
    let mut mods = MOD_NOREPEAT.0;
    let mut main_vk: Option<u16> = None;

    for part in combo.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        match part.to_ascii_uppercase().as_str() {
            "CTRL" | "CONTROL" => mods |= MOD_CONTROL.0,
            "ALT" => mods |= MOD_ALT.0,
            "SHIFT" => mods |= MOD_SHIFT.0,
            "WIN" | "SUPER" | "LWIN" | "RWIN" => mods |= MOD_WIN.0,
            other => main_vk = Some(parse_vk(other)?),
        }
    }

    main_vk
        .map(|vk| (mods, vk as u32))
        .filter(|&(mods, vk)| mods == MOD_NOREPEAT.0 || !is_solo_modifier_vk(vk))
}

const SOLO_MODIFIERS: [(u16, &str); 6] = [
    (VK_LCONTROL.0, "LCtrl"),
    (VK_RCONTROL.0, "RCtrl"),
    (VK_LSHIFT.0, "LShift"),
    (VK_RSHIFT.0, "RShift"),
    (VK_LMENU.0, "LAlt"),
    (VK_RMENU.0, "RAlt"),
];

pub fn is_solo_modifier_vk(vk: u32) -> bool {
    SOLO_MODIFIERS.iter().any(|&(solo, _)| solo as u32 == vk)
}

#[derive(Default)]
struct SoloCapture {
    seen: Vec<&'static str>,
    polled_ms: u64,
}

impl SoloCapture {
    fn poll(&mut self, down: &[&'static str], now_ms: u64) -> Option<&'static str> {
        if now_ms.saturating_sub(self.polled_ms) > 500 {
            self.seen.clear();
        }
        self.polled_ms = now_ms;
        for name in down {
            if !self.seen.contains(name) {
                self.seen.push(name);
            }
        }
        if !down.is_empty() {
            return None;
        }
        match std::mem::take(&mut self.seen)[..] {
            [name] => Some(name),
            ["LCtrl", "RAlt"] | ["RAlt", "LCtrl"] => Some("RAlt"),
            _ => None,
        }
    }
}

pub fn is_mouse_vk(vk: u32) -> bool {
    [VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2].iter().any(|button| button.0 as u32 == vk)
}

pub fn is_rewind_ui_open() -> bool {
    unsafe {
        let name = to_wide_null("Local\\RewindUiSingleInstance");
        match windows::Win32::System::Threading::OpenMutexW(
            windows::Win32::System::Threading::SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000),
            false,
            PCWSTR(name.as_ptr()),
        ) {
            Ok(h) => {
                let _ = windows::Win32::Foundation::CloseHandle(h);
                true
            }
            Err(_) => false,
        }
    }
}

pub fn is_hwnd_process_exe(hwnd: HWND, exe_name: &str) -> bool {
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    unsafe {
        let mut pid = 0_u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return false;
        }
        let Ok(proc_h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut buf = [0_u16; 260];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            proc_h,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(proc_h);
        if !ok || len == 0 {
            return false;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        Path::new(&path)
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.eq_ignore_ascii_case(exe_name))
            .unwrap_or(false)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivateResult {
    Focused,
    UserSwitched,
    TimedOut,
}

pub fn window_has_focus(hwnd: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::*;
    if hwnd.0.is_null() {
        return false;
    }
    unsafe {
        if !IsWindow(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || !IsWindowVisible(hwnd).as_bool()
            || GetForegroundWindow() != hwnd
        {
            return false;
        }
        let tid = GetWindowThreadProcessId(hwnd, None);
        if tid == 0 {
            return false;
        }
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        GetGUIThreadInfo(tid, &mut info).is_ok()
            && (info.hwndFocus == hwnd || IsChild(hwnd, info.hwndFocus).as_bool())
    }
}

pub fn window_is_shown(hwnd: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::*;
    if hwnd.0.is_null() {
        return false;
    }
    unsafe {
        if !IsWindow(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        let mut rc = RECT::default();
        GetWindowRect(hwnd, &mut rc).is_ok() && rc.right > rc.left && rc.bottom > rc.top
    }
}

pub fn activate_window(hwnd: HWND) -> ActivateResult {
    let start = std::time::Instant::now();
    let result = bring_to_front(hwnd);
    crate::log::info(
        "focus",
        &format!("Window activation: {result:?} after {} ms", start.elapsed().as_millis()),
    );
    result
}

struct SwitchWatch {
    from: isize,
    other: Option<(isize, std::time::Instant)>,
}

impl SwitchWatch {
    fn switched(
        &mut self,
        current: isize,
        target: isize,
        from_alive: bool,
        now: std::time::Instant,
    ) -> bool {
        if current == 0 || current == target || current == self.from {
            self.other = None;
            return false;
        }
        if self.from == 0 || !from_alive {
            self.from = current;
            self.other = None;
            return false;
        }
        match self.other {
            Some((other, since)) if other == current => {
                now.duration_since(since) >= std::time::Duration::from_millis(400)
            }
            _ => {
                self.other = Some((current, now));
                false
            }
        }
    }
}

fn bring_to_front(hwnd: HWND) -> ActivateResult {
    use std::time::{Duration, Instant};
    use windows::Win32::UI::WindowsAndMessaging::*;
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd) }.as_bool() {
        return ActivateResult::TimedOut;
    }
    let mut pid = 0u32;
    let _tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    let initial_fg = unsafe { GetForegroundWindow() };
    let mut watch = SwitchWatch {
        from: if initial_fg == hwnd { 0 } else { initial_fg.0 as isize },
        other: None,
    };
    let mut user_switched = || {
        let current = unsafe { GetForegroundWindow() };
        let from = HWND(watch.from as *mut _);
        let from_alive =
            unsafe { IsWindowVisible(from).as_bool() && !IsIconic(from).as_bool() };
        watch.switched(current.0 as isize, hwnd.0 as isize, from_alive, Instant::now())
    };

    unsafe {
        let _ = AllowSetForegroundWindow(pid);
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
    }

    let show_deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < show_deadline {
        if !unsafe { IsWindow(hwnd) }.as_bool() {
            return ActivateResult::TimedOut;
        }
        if window_is_shown(hwnd) && !unsafe { IsIconic(hwnd) }.as_bool() {
            break;
        }
        if user_switched() {
            return ActivateResult::UserSwitched;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    let mut attempt: u32 = 0;
    let mut last_try = Instant::now();
    let focus_deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < focus_deadline {
        if !unsafe { IsWindow(hwnd) }.as_bool() {
            return ActivateResult::TimedOut;
        }
        if window_has_focus(hwnd) {
            return ActivateResult::Focused;
        }
        if user_switched() {
            return ActivateResult::UserSwitched;
        }
        if attempt == 0 || last_try.elapsed() >= Duration::from_millis(120) {
            last_try = Instant::now();
            unsafe {
                let _ = AllowSetForegroundWindow(pid);
                match attempt {
                    0 => {
                        let _ = ShowWindow(
                            hwnd,
                            if IsIconic(hwnd).as_bool() {
                                SW_RESTORE
                            } else {
                                SW_SHOW
                            },
                        );
                        let _ = SetForegroundWindow(hwnd);
                    }
                    n if n % 4 == 1 => {
                        let _ = ShowWindow(hwnd, SW_MINIMIZE);
                        std::thread::sleep(Duration::from_millis(15));
                        let _ = ShowWindow(hwnd, SW_RESTORE);
                        let _ = SetForegroundWindow(hwnd);
                    }
                    _ => {
                        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
                        let _ = ShowWindow(
                            hwnd,
                            if IsIconic(hwnd).as_bool() {
                                SW_RESTORE
                            } else {
                                SW_SHOW
                            },
                        );
                        let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
                        let _ = SetForegroundWindow(hwnd);
                        let _ =
                            SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags | SWP_NOACTIVATE);
                    }
                }
            }
            attempt = attempt.saturating_add(1);
            if window_has_focus(hwnd) {
                return ActivateResult::Focused;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    if window_has_focus(hwnd) {
        ActivateResult::Focused
    } else {
        ActivateResult::TimedOut
    }
}

pub fn activate_own_window_async() {
    if let Some(hwnd) = find_own_main_hwnd() {
        let raw = hwnd.0 as isize;
        std::thread::spawn(move || {
            let _ = activate_window(HWND(raw as *mut _));
        });
    }
}

pub fn acquire_ui_single_instance_or_focus() -> Option<isize> {
    unsafe {
        let name = to_wide_null("Local\\RewindUiSingleInstance");
        let h = windows::Win32::System::Threading::CreateMutexW(
            None,
            false,
            PCWSTR(name.as_ptr()),
        )
        .ok()?;
        let already = windows::Win32::Foundation::GetLastError()
            == windows::Win32::Foundation::ERROR_ALREADY_EXISTS;
        if already {
            let _ = windows::Win32::Foundation::CloseHandle(h);
            let title = to_wide_null("Rewind");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            loop {
                let hwnd = windows::Win32::UI::WindowsAndMessaging::FindWindowW(
                    PCWSTR::null(),
                    PCWSTR(title.as_ptr()),
                )
                .unwrap_or_default();
                if !hwnd.0.is_null() && is_hwnd_process_exe(hwnd, "rewind.exe") {
                    let _ = activate_window(hwnd);
                    break;
                }
                if std::time::Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            return None;
        }
        Some(h.0 as isize)
    }
}

pub fn is_ui_instance_alive() -> bool {
    unsafe {
        let name = to_wide_null("Local\\RewindUiSingleInstance");
        match windows::Win32::System::Threading::OpenMutexW(
            windows::Win32::System::Threading::SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000),
            false,
            PCWSTR(name.as_ptr()),
        ) {
            Ok(h) => {
                let _ = windows::Win32::Foundation::CloseHandle(h);
                true
            }
            Err(_) => {
                windows::Win32::Foundation::GetLastError()
                    == windows::Win32::Foundation::ERROR_ACCESS_DENIED
            }
        }
    }
}

const RUN_REG_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_REG_VAL: &str = "RewindCaptureDaemon";
pub const STARTUP_TASK_NAME: &str = "RewindCaptureDaemon";

pub fn system_exe(name: &str) -> std::path::PathBuf {
    let root = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
    root.join("System32").join(name)
}

pub fn harden_dll_search_order() {
    unsafe {
        let _ = windows::Win32::System::LibraryLoader::SetDefaultDllDirectories(
            windows::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
    }
}

pub fn harden_dll_search_order_gpu_safe() {
    unsafe {
        let empty = [0_u16];
        let _ = windows::Win32::System::LibraryLoader::SetDllDirectoryW(PCWSTR(empty.as_ptr()));
    }
}

pub fn enable_per_monitor_dpi_awareness() {
    #[link(name = "user32")]
    extern "system" {
        fn SetProcessDpiAwarenessContext(value: isize) -> BOOL;
    }
    const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: isize = -4;
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn is_packaged() -> bool {
    use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
    use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
    static PACKAGED: OnceLock<bool> = OnceLock::new();
    *PACKAGED.get_or_init(|| {
        let mut len = 0_u32;
        unsafe { GetCurrentPackageFullName(&mut len, PWSTR::null()) == ERROR_INSUFFICIENT_BUFFER }
    })
}

pub fn package_local_state_dir() -> Option<PathBuf> {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFamilyName;
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        let mut name = [0_u16; 128];
        let mut len = name.len() as u32;
        let found = unsafe { GetCurrentPackageFamilyName(&mut len, PWSTR(name.as_mut_ptr())) };
        if found != ERROR_SUCCESS {
            return None;
        }
        let family = String::from_utf16_lossy(&name[..(len as usize).saturating_sub(1)]);
        let local = std::env::var_os("LOCALAPPDATA")?;
        Some(PathBuf::from(local).join("Packages").join(family).join("LocalState"))
    })
    .clone()
}

pub fn spawn_rewind_program(exe: &Path) -> std::io::Result<u32> {
    if is_packaged() {
        spawn_inside_package(exe)
    } else {
        Command::new(exe).spawn().map(|child| child.id())
    }
}

fn spawn_inside_package(exe: &Path) -> std::io::Result<u32> {
    use windows::Win32::System::Threading::{
        CreateProcessW, DeleteProcThreadAttributeList, InitializeProcThreadAttributeList,
        UpdateProcThreadAttribute, CREATE_NO_WINDOW, EXTENDED_STARTUPINFO_PRESENT,
        LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_DESKTOP_APP_POLICY,
        STARTUPINFOEXW,
    };
    const RUN_INSIDE_PACKAGE: u32 = 0x04;

    let path = to_wide_null(&exe.to_string_lossy());
    let mut command_line = to_wide_null(&startup_command_line(exe));
    let policy = RUN_INSIDE_PACKAGE;
    unsafe {
        let mut size = 0_usize;
        let _ = InitializeProcThreadAttributeList(
            LPPROC_THREAD_ATTRIBUTE_LIST::default(),
            1,
            0,
            &mut size,
        );
        let mut buffer = vec![0_usize; size.div_ceil(std::mem::size_of::<usize>())];
        let attributes = LPPROC_THREAD_ATTRIBUTE_LIST(buffer.as_mut_ptr().cast());
        InitializeProcThreadAttributeList(attributes, 1, 0, &mut size)?;
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        startup.lpAttributeList = attributes;
        let mut process = PROCESS_INFORMATION::default();
        let started = UpdateProcThreadAttribute(
            attributes,
            0,
            PROC_THREAD_ATTRIBUTE_DESKTOP_APP_POLICY as usize,
            Some((&policy as *const u32).cast()),
            std::mem::size_of::<u32>(),
            None,
            None,
        )
        .and_then(|()| {
            CreateProcessW(
                PCWSTR(path.as_ptr()),
                PWSTR(command_line.as_mut_ptr()),
                None,
                None,
                false,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW,
                None,
                PCWSTR::null(),
                &startup.StartupInfo,
                &mut process,
            )
        });
        DeleteProcThreadAttributeList(attributes);
        started?;
        let _ = CloseHandle(process.hThread);
        let _ = CloseHandle(process.hProcess);
        Ok(process.dwProcessId)
    }
}

const PACKAGE_STARTUP_TASK_ID: &str = "RewindDaemonStartup";

fn startup_state_is_on(state: StartupTaskState) -> bool {
    matches!(state, StartupTaskState::Enabled | StartupTaskState::EnabledByPolicy)
}

fn startup_enable_result(state: StartupTaskState) -> Result<(), String> {
    if startup_state_is_on(state) {
        return Ok(());
    }
    Err(match state {
        StartupTaskState::DisabledByUser => {
            "Startup is turned off for Rewind in Windows. Turn it on in Task Manager, under Startup apps."
        }
        StartupTaskState::DisabledByPolicy => "Your organization does not let Rewind start with Windows.",
        _ => "Windows did not turn on startup for Rewind.",
    }
    .to_owned())
}

fn with_package_startup_task<T: Send>(
    action: impl FnOnce(StartupTask) -> windows::core::Result<T> + Send,
) -> Result<T, String> {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                StartupTask::GetAsync(&HSTRING::from(PACKAGE_STARTUP_TASK_ID))
                    .and_then(|task| task.get())
                    .and_then(action)
                    .map_err(|e| format!("Windows startup setting failed: {e}"))
            })
            .join()
            .unwrap_or_else(|_| Err("Windows startup setting failed".to_owned()))
    })
}

fn run_hidden(program: &str, args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    Command::new(system_exe(program))
        .args(args)
        .creation_flags(0x0800_0000)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn delete_run_value() {
    let _ = run_hidden("reg.exe", &["delete", RUN_REG_KEY, "/v", RUN_REG_VAL, "/f"]);
}

fn run_entry_exists() -> bool {
    run_hidden("reg.exe", &["query", RUN_REG_KEY, "/v", RUN_REG_VAL])
}

fn legacy_startup_task_exists() -> bool {
    run_hidden("schtasks.exe", &["query", "/tn", STARTUP_TASK_NAME])
}

/// Deletes the pre-1.7.3 highest-privilege logon task. Returns true once the
/// task is gone, including when it never existed. Never fails or prompts.
pub fn remove_legacy_startup_task() -> bool {
    if !legacy_startup_task_exists() {
        return true;
    }
    run_hidden("schtasks.exe", &["delete", "/tn", STARTUP_TASK_NAME, "/f"])
        || !legacy_startup_task_exists()
}

pub fn startup_command_line(daemon_exe: &Path) -> String {
    format!("\"{}\"", daemon_exe.to_string_lossy())
}

pub fn is_start_with_windows_enabled() -> bool {
    if is_packaged() {
        return with_package_startup_task(|task| task.State()).is_ok_and(startup_state_is_on);
    }
    run_entry_exists() || legacy_startup_task_exists()
}

/// Registers Rewind to start with Windows at the user's normal integrity level
/// via the per-user Run key. No scheduled task or administrator rights needed.
pub fn set_start_with_windows(enabled: bool, daemon_exe: &Path) -> Result<(), String> {
    if is_packaged() {
        return if enabled {
            with_package_startup_task(|task| task.RequestEnableAsync()?.get())
                .and_then(startup_enable_result)
        } else {
            with_package_startup_task(|task| task.Disable())
        };
    }
    let legacy_removed = remove_legacy_startup_task();
    if !enabled {
        delete_run_value();
        if !legacy_removed {
            return Err(format!(
                "Could not remove the old elevated startup task \"{STARTUP_TASK_NAME}\". Remove it in Task Scheduler."
            ));
        }
        return Ok(());
    }
    let task_cmd = startup_command_line(daemon_exe);
    if run_hidden(
        "reg.exe",
        &[
            "add",
            RUN_REG_KEY,
            "/v",
            RUN_REG_VAL,
            "/t",
            "REG_SZ",
            "/d",
            &task_cmd,
            "/f",
        ],
    ) {
        if !legacy_removed {
            crate::log::warn(
                "startup",
                "could not remove legacy elevated startup task; delete \\RewindCaptureDaemon in Task Scheduler",
            );
        }
        return Ok(());
    }
    Err("Failed to register Rewind startup entry".to_owned())
}

pub fn copy_file_to_clipboard(file_path: &str) -> bool {
    if !Path::new(file_path).exists() {
        return false;
    }
    let mut wide_path = to_wide_null(file_path);
    wide_path.push(0);

    let header_size = std::mem::size_of::<DROPFILES>();
    let total_bytes = header_size + wide_path.len() * 2;
    let df = DROPFILES {
        pFiles: header_size as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: FALSE,
        fWide: TRUE,
    };

    unsafe {
        if OpenClipboard(HWND::default()).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, total_bytes) else {
            let _ = CloseClipboard();
            return false;
        };
        let ptr = GlobalLock(hmem) as *mut u8;
        if ptr.is_null() {
            let _ = windows::Win32::Foundation::GlobalFree(hmem);
            let _ = CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(&df as *const DROPFILES as *const u8, ptr, header_size);
        std::ptr::copy_nonoverlapping(
            wide_path.as_ptr() as *const u8,
            ptr.add(header_size),
            wide_path.len() * 2,
        );
        let _ = GlobalUnlock(hmem);
        let ok = SetClipboardData(15, HANDLE(hmem.0)).is_ok();
        if !ok {
            let _ = windows::Win32::Foundation::GlobalFree(hmem);
        }
        let _ = CloseClipboard();
        ok
    }
}

unsafe fn alloc_hglobal_bytes(data: &[u8]) -> Option<windows::Win32::Foundation::HGLOBAL> {
    let hmem = GlobalAlloc(GMEM_MOVEABLE, data.len()).ok()?;
    let ptr = GlobalLock(hmem) as *mut u8;
    if ptr.is_null() {
        let _ = windows::Win32::Foundation::GlobalFree(hmem);
        return None;
    }
    std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
    let _ = GlobalUnlock(hmem);
    Some(hmem)
}

/// Copies a lossless image to the Windows clipboard using both the registered
/// `PNG` format (for alpha-preserving apps like Discord/browsers) and `CF_DIB`
/// (32-bit bottom-up BI_RGB fallback for legacy apps).
pub fn copy_lossless_image_to_clipboard(dib_bytes: &[u8], png_bytes: &[u8]) -> bool {
    if dib_bytes.is_empty() && png_bytes.is_empty() {
        return false;
    }
    unsafe {
        if OpenClipboard(HWND::default()).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let mut any_ok = false;

        if !png_bytes.is_empty() {
            let png_name = to_wide_null("PNG");
            let png_fmt = RegisterClipboardFormatW(PCWSTR(png_name.as_ptr()));
            if png_fmt != 0 {
                if let Some(hmem) = alloc_hglobal_bytes(png_bytes) {
                    if SetClipboardData(png_fmt, HANDLE(hmem.0)).is_ok() {
                        any_ok = true;
                    } else {
                        let _ = windows::Win32::Foundation::GlobalFree(hmem);
                    }
                }
            }
        }

        if !dib_bytes.is_empty() {
            if let Some(hmem) = alloc_hglobal_bytes(dib_bytes) {
                // CF_DIB = 8
                if SetClipboardData(8, HANDLE(hmem.0)).is_ok() {
                    any_ok = true;
                } else {
                    let _ = windows::Win32::Foundation::GlobalFree(hmem);
                }
            }
        }

        let _ = CloseClipboard();
        any_ok
    }
}

const EXPLORER_ADVANCED_REG_KEY: &str = r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const DISABLED_HOTKEYS_REG_VAL: &str = "DisabledHotkeys";

/// Enables or disables Windows Explorer's built-in `Win+Shift+S` hotkey via
/// `HKCU\...\Explorer\Advanced\DisabledHotkeys`, preserving any other letters.
pub fn set_win_shift_s_disabled(disabled: bool) -> Result<(), String> {
    if is_packaged() {
        return Ok(());
    }
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let current = Command::new("reg.exe")
        .args(["query", EXPLORER_ADVANCED_REG_KEY, "/v", DISABLED_HOTKEYS_REG_VAL])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            let text = String::from_utf8_lossy(&o.stdout);
            text.lines()
                .find(|l| l.contains(DISABLED_HOTKEYS_REG_VAL))
                .and_then(|l| l.split_whitespace().last())
                .map(str::to_owned)
        })
        .unwrap_or_default();

    let mut chars: String = current
        .chars()
        .filter(|c| !c.eq_ignore_ascii_case(&'S'))
        .collect();
    if disabled {
        chars.push('S');
    }

    if chars.is_empty() {
        let _ = run_hidden(
            "reg.exe",
            &[
                "delete",
                EXPLORER_ADVANCED_REG_KEY,
                "/v",
                DISABLED_HOTKEYS_REG_VAL,
                "/f",
            ],
        );
        return Ok(());
    }

    if run_hidden(
        "reg.exe",
        &[
            "add",
            EXPLORER_ADVANCED_REG_KEY,
            "/v",
            DISABLED_HOTKEYS_REG_VAL,
            "/t",
            "REG_SZ",
            "/d",
            &chars,
            "/f",
        ],
    ) {
        Ok(())
    } else {
        Err("Failed to update Explorer DisabledHotkeys registry value".to_owned())
    }
}

pub struct TimerPeriodGuard;

impl TimerPeriodGuard {
    pub fn acquire_1ms() -> Self {
        #[link(name = "winmm")]
        extern "system" {
            fn timeBeginPeriod(uPeriod: u32) -> u32;
        }
        unsafe {
            let _ = timeBeginPeriod(1);
        }
        Self
    }
}

impl Drop for TimerPeriodGuard {
    fn drop(&mut self) {
        #[link(name = "winmm")]
        extern "system" {
            fn timeEndPeriod(uPeriod: u32) -> u32;
        }
        unsafe {
            let _ = timeEndPeriod(1);
        }
    }
}

pub fn boost_current_thread_priority() {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
    };
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }
}

pub struct HighResTimer {
    handle: HANDLE,
}

impl HighResTimer {
    pub fn new() -> Option<Self> {
        unsafe {
            let h = CreateWaitableTimerExW(
                None,
                PCWSTR::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
            .or_else(|_| CreateWaitableTimerExW(None, PCWSTR::null(), 0, TIMER_ALL_ACCESS.0))
            .ok()?;
            Some(Self { handle: h })
        }
    }

    pub fn wait_100ns(&self, delta_100ns: i64) {
        if delta_100ns <= 0 {
            return;
        }
        let due: i64 = -delta_100ns;
        unsafe {
            if SetWaitableTimer(self.handle, &due, 0, None, None, false).is_ok() {
                let _ = WaitForSingleObject(self.handle, 250);
            }
        }
    }
}

impl Drop for HighResTimer {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

static SAVED_FS_RECT: Mutex<Option<RECT>> = Mutex::new(None);

pub fn own_window_rect() -> Option<(i32, i32, i32, i32)> {
    unsafe {
        let hwnd = find_own_main_hwnd()?;
        if IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_ok() {
            Some((rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top))
        } else {
            None
        }
    }
}

pub fn own_client_size() -> Option<(i32, i32)> {
    unsafe {
        let hwnd = find_own_main_hwnd()?;
        if IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut rc = RECT::default();
        if GetClientRect(hwnd, &mut rc).is_ok() {
            Some((rc.right - rc.left, rc.bottom - rc.top))
        } else {
            None
        }
    }
}

pub fn own_monitor_logical_height() -> Option<f32> {
    unsafe {
        let hwnd = find_own_main_hwnd()?;
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return None;
        }
        let h_px = (mi.rcMonitor.bottom - mi.rcMonitor.top).max(0) as f32;
        let scale = (query_monitor_dpi(mon) as f32 / 96.0).max(0.5);
        (h_px > 0.0).then_some(h_px / scale)
    }
}

pub fn monitor_refresh_hz(monitor: windows::Win32::Graphics::Gdi::HMONITOR) -> Option<u32> {
    use windows::Win32::Graphics::Gdi::MONITORINFOEXW;
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    unsafe {
        GetMonitorInfoW(monitor, &mut mi.monitorInfo as *mut _)
            .as_bool()
            .then(|| current_refresh_hz(PCWSTR(mi.szDevice.as_ptr())))?
    }
}

unsafe fn current_refresh_hz(device: PCWSTR) -> Option<u32> {
    use windows::Win32::Graphics::Gdi::{EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS};
    let mut dm = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
    let got = EnumDisplaySettingsW(device, ENUM_CURRENT_SETTINGS, &mut dm).as_bool();
    Some(dm.dmDisplayFrequency).filter(|hz| got && (24..=1000).contains(hz))
}

pub fn display_refresh_hz() -> u32 {
    unsafe {
        find_own_main_hwnd()
            .and_then(|hwnd| monitor_refresh_hz(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)))
            .or_else(|| current_refresh_hz(PCWSTR::null()))
            .unwrap_or(60)
    }
}

static SAVED_FS_PAD: std::sync::Mutex<(i32, i32, i32, i32)> = std::sync::Mutex::new((0, 0, 0, 0));

pub fn fullscreen_pad_px() -> (i32, i32, i32, i32) {
    SAVED_FS_PAD.lock().map(|g| *g).unwrap_or((0, 0, 0, 0))
}

pub fn set_active_window_borderless_fullscreen(fullscreen: bool) -> bool {
    let marker = crate::config::AppConfig::app_data_dir().join(".fullscreen_active");
    if fullscreen {
        let _ = std::fs::write(&marker, b"1");
    } else {
        let _ = std::fs::remove_file(&marker);
        if let Ok(mut p) = SAVED_FS_PAD.lock() {
            *p = (0, 0, 0, 0);
        }
    }
    unsafe {
        let Some(hwnd) = find_own_main_hwnd() else {
            return false;
        };
        if fullscreen {
            if IsZoomed(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            if let Ok(mut guard) = SAVED_FS_RECT.lock() {
                if guard.is_none() {
                    let mut cur = RECT::default();
                    if GetWindowRect(hwnd, &mut cur).is_ok() {
                        *guard = Some(cur);
                    }
                }
            }
            let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(mon, &mut mi).as_bool() {
                return false;
            }
            let rc = mi.rcMonitor;
            let cx = rc.left + (rc.right - rc.left) / 2;
            let cy = rc.top + (rc.bottom - rc.top) / 2;
            let has_mon = |x: i32, y: i32| -> bool {
                !windows::Win32::Graphics::Gdi::MonitorFromPoint(
                    windows::Win32::Foundation::POINT { x, y },
                    windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONULL,
                )
                .0
                .is_null()
            };
            // Extend 1px beyond an unshared monitor edge so OpenGL ICDs (AMD/NVIDIA)
            // do not promote the borderless window into Direct Flip DWM-bypass,
            // which drops WGC/DWM window captures (Discord stream) to 0 fps.
            let (pl, pt, pr, pb) = if !has_mon(cx, rc.bottom + 1) {
                (0, 0, 0, 1)
            } else if !has_mon(cx, rc.top - 1) {
                (0, 1, 0, 0)
            } else if !has_mon(rc.right + 1, cy) {
                (0, 0, 1, 0)
            } else if !has_mon(rc.left - 1, cy) {
                (1, 0, 0, 0)
            } else {
                (0, 0, 0, 1)
            };
            if let Ok(mut p) = SAVED_FS_PAD.lock() {
                *p = (pl, pt, pr, pb);
            }
            SetWindowPos(
                hwnd,
                HWND_TOP,
                rc.left - pl,
                rc.top - pt,
                (rc.right - rc.left) + pl + pr,
                (rc.bottom - rc.top) + pt + pb,
                SWP_FRAMECHANGED | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
            )
            .is_ok()
        } else {
            let saved = SAVED_FS_RECT.lock().ok().and_then(|mut g| g.take());
            if let Some(rc) = saved {
                SetWindowPos(
                    hwnd,
                    HWND_NOTOPMOST,
                    rc.left,
                    rc.top,
                    rc.right - rc.left,
                    rc.bottom - rc.top,
                    SWP_FRAMECHANGED | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
                )
                .is_ok()
            } else {
                true
            }
        }
    }
}

fn vk_from_layout_char(ch: char, fallback: u16) -> u16 {
    let res = unsafe { VkKeyScanW(ch as u16) };
    if res != -1 && ((res >> 8) & 0xFF) == 0 {
        (res as u16) & 0xFF
    } else {
        fallback
    }
}

fn vk_to_token(vk: u16) -> Option<String> {
    if let Some((_, name)) = SOLO_MODIFIERS.iter().find(|&&(solo, _)| solo == vk) {
        return Some((*name).to_owned());
    }
    let s = match vk {
        x if x == VK_MBUTTON.0 => "Mouse 3",
        x if x == VK_XBUTTON1.0 => "Mouse 4",
        x if x == VK_XBUTTON2.0 => "Mouse 5",
        x if x == VK_F1.0 => "F1",
        x if x == VK_F2.0 => "F2",
        x if x == VK_F3.0 => "F3",
        x if x == VK_F4.0 => "F4",
        x if x == VK_F5.0 => "F5",
        x if x == VK_F6.0 => "F6",
        x if x == VK_F7.0 => "F7",
        x if x == VK_F8.0 => "F8",
        x if x == VK_F9.0 => "F9",
        x if x == VK_F10.0 => "F10",
        x if x == VK_F11.0 => "F11",
        x if x == VK_F12.0 => "F12",
        x if x == VK_F13.0 => "F13",
        x if x == VK_F14.0 => "F14",
        x if x == VK_F15.0 => "F15",
        x if x == VK_F16.0 => "F16",
        x if x == VK_F17.0 => "F17",
        x if x == VK_F18.0 => "F18",
        x if x == VK_F19.0 => "F19",
        x if x == VK_F20.0 => "F20",
        x if x == VK_F21.0 => "F21",
        x if x == VK_F22.0 => "F22",
        x if x == VK_F23.0 => "F23",
        x if x == VK_F24.0 => "F24",
        x if x == VK_SPACE.0 => "Space",
        x if x == VK_TAB.0 => "Tab",
        x if x == VK_RETURN.0 => "Enter",
        x if x == VK_BACK.0 => "Backspace",
        x if x == VK_INSERT.0 => "Insert",
        x if x == VK_DELETE.0 => "Delete",
        x if x == VK_HOME.0 => "Home",
        x if x == VK_END.0 => "End",
        x if x == VK_PRIOR.0 => "PageUp",
        x if x == VK_NEXT.0 => "PageDown",
        x if x == VK_UP.0 => "Up",
        x if x == VK_DOWN.0 => "Down",
        x if x == VK_LEFT.0 => "Left",
        x if x == VK_RIGHT.0 => "Right",
        x if x == VK_NUMPAD0.0 => "Numpad0",
        x if x == VK_NUMPAD1.0 => "Numpad1",
        x if x == VK_NUMPAD2.0 => "Numpad2",
        x if x == VK_NUMPAD3.0 => "Numpad3",
        x if x == VK_NUMPAD4.0 => "Numpad4",
        x if x == VK_NUMPAD5.0 => "Numpad5",
        x if x == VK_NUMPAD6.0 => "Numpad6",
        x if x == VK_NUMPAD7.0 => "Numpad7",
        x if x == VK_NUMPAD8.0 => "Numpad8",
        x if x == VK_NUMPAD9.0 => "Numpad9",
        x if x == VK_MULTIPLY.0 => "Numpad*",
        x if x == VK_ADD.0 => "NumpadAdd",
        x if x == VK_SUBTRACT.0 => "Numpad-",
        x if x == VK_DECIMAL.0 => "Numpad.",
        x if x == VK_DIVIDE.0 => "Numpad/",
        x if x == VK_SNAPSHOT.0 => "PrintScreen",
        x if x == VK_PAUSE.0 => "Pause",
        x if x == VK_SCROLL.0 => "ScrollLock",
        x if x == VK_CAPITAL.0 => "CapsLock",
        x if x == VK_NUMLOCK.0 => "NumLock",
        x if x == VK_OEM_1.0 => "OEM_1",
        x if x == VK_OEM_PLUS.0 => "OEM_PLUS",
        x if x == VK_OEM_COMMA.0 => "OEM_COMMA",
        x if x == VK_OEM_MINUS.0 => "OEM_MINUS",
        x if x == VK_OEM_PERIOD.0 => "OEM_PERIOD",
        x if x == VK_OEM_2.0 => "OEM_2",
        x if x == VK_OEM_3.0 => "OEM_3",
        x if x == VK_OEM_4.0 => "OEM_4",
        x if x == VK_OEM_5.0 => "OEM_5",
        x if x == VK_OEM_6.0 => "OEM_6",
        x if x == VK_OEM_7.0 => "OEM_7",
        x if x == VK_OEM_8.0 => "OEM_8",
        x if x == VK_OEM_102.0 => "OEM_102",
        0x30..=0x39 | 0x41..=0x5A => return Some((vk as u8 as char).to_string()),
        _ => return Some(format!("VK_0x{vk:02X}")),
    };
    Some(s.to_owned())
}

pub fn poll_pressed_hotkey_combo() -> Option<String> {
    static STARTED: OnceLock<std::time::Instant> = OnceLock::new();
    static SOLO: std::sync::Mutex<Option<SoloCapture>> = std::sync::Mutex::new(None);
    let mut solo = SOLO.lock().unwrap_or_else(|e| e.into_inner());
    let solo = solo.get_or_insert_with(SoloCapture::default);
    unsafe {
        if find_own_main_hwnd()
            != Some(windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow())
        {
            return None;
        }
        let ctrl_down = (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
        let alt_down = (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0;
        let shift_down = (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
        if !ctrl_down
            && !alt_down
            && !shift_down
            && (GetAsyncKeyState(VK_ESCAPE.0 as i32) as u16 & 0x8000) != 0
        {
            return Some("None".to_owned());
        }
        for vk in [VK_MBUTTON.0, VK_XBUTTON1.0, VK_XBUTTON2.0]
            .into_iter()
            .chain(0x08_u16..=0xFE)
        {
            if matches!(
                vk,
                0x0A..=0x0B
                    | 0x0E..=0x0F
                    | 0x10..=0x12
                    | 0x15..=0x1A
                    | 0x1B..=0x1F
                    | 0x3A..=0x40
                    | 0x5B..=0x5F
                    | 0x88..=0x8F
                    | 0x92..=0x9F
                    | 0xA0..=0xA5
                    | 0xB8..=0xB9
                    | 0xC1..=0xDA
                    | 0xE0..=0xE1
                    | 0xE3..=0xE4
                    | 0xE6..=0xFF
            ) {
                continue;
            }
            if (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 {
                let token = vk_to_token(vk)?;
                let mut parts: Vec<String> = Vec::new();
                if ctrl_down {
                    parts.push("Ctrl".to_owned());
                }
                if alt_down {
                    parts.push("Alt".to_owned());
                }
                if shift_down {
                    parts.push("Shift".to_owned());
                }
                parts.push(token);
                solo.seen.clear();
                return Some(parts.join("+"));
            }
        }
        let down: Vec<&'static str> = SOLO_MODIFIERS
            .iter()
            .filter(|(vk, _)| GetAsyncKeyState(*vk as i32) < 0)
            .map(|&(_, name)| name)
            .collect();
        let now_ms = STARTED.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64;
        solo.poll(&down, now_ms).map(str::to_owned)
    }
}

fn friendly_media_vk_label(vk: u16) -> Option<&'static str> {
    match vk {
        0xAD => Some("Mute"),
        0xAE => Some("Vol-"),
        0xAF => Some("Vol+"),
        0xB0 => Some("Next"),
        0xB1 => Some("Prev"),
        0xB2 => Some("Stop"),
        0xB3 => Some("Play/Pause"),
        _ => None,
    }
}

pub fn hotkey_display_label(combo: &str) -> String {
    let parts: Vec<String> = combo
        .split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|part| {
            let up = part.to_ascii_uppercase();
            if up == "NUMPADADD" {
                return "Numpad+".to_owned();
            }
            if up.starts_with("OEM_") || up.starts_with("VK_0X") {
                if let Some(vk) = parse_vk(&up) {
                    if let Some(media) = friendly_media_vk_label(vk) {
                        return media.to_owned();
                    }
                    let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) };
                    if scan != 0 {
                        let ext = if matches!(
                            vk,
                            0x21..=0x28 | 0x2D..=0x2E | 0x6F | 0x90 | 0xE2
                        ) {
                            0x0100_0000_i32
                        } else {
                            0
                        };
                        let mut buf = [0_u16; 32];
                        let len = unsafe {
                            GetKeyNameTextW(((scan as i32) << 16) | ext, &mut buf)
                        };
                        if len > 0 {
                            let label = String::from_utf16_lossy(&buf[..len as usize]);
                            if !label.trim().is_empty() {
                                return label;
                            }
                        }
                    }
                }
            }
            part.to_owned()
        })
        .collect();
    if parts.is_empty() {
        "None".to_owned()
    } else {
        parts.join("+")
    }
}

fn parse_vk(name: &str) -> Option<u16> {
    if let Some((vk, _)) = SOLO_MODIFIERS.iter().find(|(_, solo)| solo.eq_ignore_ascii_case(name)) {
        return Some(*vk);
    }
    match name {
        "F1" => Some(VK_F1.0),
        "F2" => Some(VK_F2.0),
        "F3" => Some(VK_F3.0),
        "F4" => Some(VK_F4.0),
        "F5" => Some(VK_F5.0),
        "F6" => Some(VK_F6.0),
        "F7" => Some(VK_F7.0),
        "F8" => Some(VK_F8.0),
        "F9" => Some(VK_F9.0),
        "F10" => Some(VK_F10.0),
        "F11" => Some(VK_F11.0),
        "F12" => Some(VK_F12.0),
        "F13" => Some(VK_F13.0),
        "F14" => Some(VK_F14.0),
        "F15" => Some(VK_F15.0),
        "F16" => Some(VK_F16.0),
        "F17" => Some(VK_F17.0),
        "F18" => Some(VK_F18.0),
        "F19" => Some(VK_F19.0),
        "F20" => Some(VK_F20.0),
        "F21" => Some(VK_F21.0),
        "F22" => Some(VK_F22.0),
        "F23" => Some(VK_F23.0),
        "F24" => Some(VK_F24.0),
        "MOUSE 3" | "MOUSE3" | "MBUTTON" | "MIDDLE" | "MB3" | "M3" => Some(VK_MBUTTON.0),
        "MOUSE 4" | "MOUSE4" | "XBUTTON1" | "MB4" | "M4" => Some(VK_XBUTTON1.0),
        "MOUSE 5" | "MOUSE5" | "XBUTTON2" | "MB5" | "M5" => Some(VK_XBUTTON2.0),
        "SPACE" => Some(VK_SPACE.0),
        "TAB" => Some(VK_TAB.0),
        "ENTER" | "RETURN" => Some(VK_RETURN.0),
        "BACKSPACE" => Some(VK_BACK.0),
        "INSERT" => Some(VK_INSERT.0),
        "DELETE" | "DEL" => Some(VK_DELETE.0),
        "HOME" => Some(VK_HOME.0),
        "END" => Some(VK_END.0),
        "PAGEUP" | "PGUP" => Some(VK_PRIOR.0),
        "PAGEDOWN" | "PGDN" => Some(VK_NEXT.0),
        "UP" => Some(VK_UP.0),
        "DOWN" => Some(VK_DOWN.0),
        "LEFT" => Some(VK_LEFT.0),
        "RIGHT" => Some(VK_RIGHT.0),
        "NUMPAD0" => Some(VK_NUMPAD0.0),
        "NUMPAD1" => Some(VK_NUMPAD1.0),
        "NUMPAD2" => Some(VK_NUMPAD2.0),
        "NUMPAD3" => Some(VK_NUMPAD3.0),
        "NUMPAD4" => Some(VK_NUMPAD4.0),
        "NUMPAD5" => Some(VK_NUMPAD5.0),
        "NUMPAD6" => Some(VK_NUMPAD6.0),
        "NUMPAD7" => Some(VK_NUMPAD7.0),
        "NUMPAD8" => Some(VK_NUMPAD8.0),
        "NUMPAD9" => Some(VK_NUMPAD9.0),
        "NUMPAD*" => Some(VK_MULTIPLY.0),
        "NUMPADADD" | "NUMPAD+" => Some(VK_ADD.0),
        "NUMPAD-" => Some(VK_SUBTRACT.0),
        "NUMPAD." => Some(VK_DECIMAL.0),
        "NUMPAD/" => Some(VK_DIVIDE.0),
        "PRINTSCREEN" => Some(VK_SNAPSHOT.0),
        "PAUSE" => Some(VK_PAUSE.0),
        "SCROLLLOCK" => Some(VK_SCROLL.0),
        "CAPSLOCK" => Some(VK_CAPITAL.0),
        "NUMLOCK" => Some(VK_NUMLOCK.0),
        "OEM_1" => Some(VK_OEM_1.0),
        "OEM_PLUS" => Some(VK_OEM_PLUS.0),
        "OEM_COMMA" => Some(VK_OEM_COMMA.0),
        "OEM_MINUS" => Some(VK_OEM_MINUS.0),
        "OEM_PERIOD" => Some(VK_OEM_PERIOD.0),
        "OEM_2" => Some(VK_OEM_2.0),
        "OEM_3" => Some(VK_OEM_3.0),
        "OEM_4" => Some(VK_OEM_4.0),
        "OEM_5" => Some(VK_OEM_5.0),
        "OEM_6" => Some(VK_OEM_6.0),
        "OEM_7" => Some(VK_OEM_7.0),
        "OEM_8" => Some(VK_OEM_8.0),
        "OEM_102" => Some(VK_OEM_102.0),
        "-" => Some(vk_from_layout_char('-', VK_OEM_MINUS.0)),
        "=" => Some(vk_from_layout_char('=', VK_OEM_PLUS.0)),
        "PLUS" => Some(vk_from_layout_char('+', VK_OEM_PLUS.0)),
        "[" => Some(vk_from_layout_char('[', VK_OEM_4.0)),
        "]" => Some(vk_from_layout_char(']', VK_OEM_6.0)),
        "\\" => Some(vk_from_layout_char('\\', VK_OEM_5.0)),
        ";" => Some(vk_from_layout_char(';', VK_OEM_1.0)),
        "'" => Some(vk_from_layout_char('\'', VK_OEM_7.0)),
        "," => Some(vk_from_layout_char(',', VK_OEM_COMMA.0)),
        "." => Some(vk_from_layout_char('.', VK_OEM_PERIOD.0)),
        "/" => Some(vk_from_layout_char('/', VK_OEM_2.0)),
        "`" => Some(vk_from_layout_char('`', VK_OEM_3.0)),
        s if s.starts_with("VK_0X") => u16::from_str_radix(&s[5..], 16)
            .ok()
            .filter(|&v| (0x08..=0xFE).contains(&v) && !matches!(v, 0x10..=0x12 | 0xA0..=0xA5)),
        s if s.len() == 1 => {
            let b = s.as_bytes()[0];
            if b.is_ascii_alphanumeric() {
                Some(b as u16)
            } else {
                None
            }
        }
        _ => None,
    }
}

pub fn hide_path(path: &Path) {
    let vpath = verbatim_path(path);
    let wide: Vec<u16> = vpath
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let attrs = GetFileAttributesW(PCWSTR(wide.as_ptr()));
        if attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_HIDDEN.0) == 0 {
            let _ = SetFileAttributesW(
                PCWSTR(wide.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(attrs | FILE_ATTRIBUTE_HIDDEN.0),
            );
        }
    }
}

pub fn move_to_recycle_bin(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let raw = abs.to_string_lossy();
    let unc_fixed;
    let clean = if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        unc_fixed = format!(r"\\{rest}");
        unc_fixed.as_str()
    } else {
        raw.strip_prefix(r"\\?\").unwrap_or(&raw)
    };
    let wide: Vec<u16> = std::ffi::OsStr::new(clean)
        .encode_wide()
        .chain(std::iter::once(0))
        .chain(std::iter::once(0))
        .collect();
    let mut op = SHFILEOPSTRUCTW {
        hwnd: HWND::default(),
        wFunc: FO_DELETE,
        pFrom: PCWSTR(wide.as_ptr()),
        pTo: PCWSTR::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI).0 as u16,
        fAnyOperationsAborted: FALSE,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: PCWSTR::null(),
    };
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc == 0 && !op.fAnyOperationsAborted.as_bool() && !path.exists() {
        return Ok(());
    }
    Err(format!("Failed to move {} to Recycle Bin (rc={rc})", path.display()))
}

#[repr(C)]
struct SystemPowerStatusRaw {
    ac_line_status: u8,
    battery_flag: u8,
    battery_life_percent: u8,
    system_status_flag: u8,
    battery_life_time: u32,
    battery_full_life_time: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetSystemPowerStatus(lp_system_power_status: *mut SystemPowerStatusRaw) -> i32;
}

pub fn is_on_battery_or_power_saver() -> bool {
    let mut status = SystemPowerStatusRaw {
        ac_line_status: 255,
        battery_flag: 255,
        battery_life_percent: 255,
        system_status_flag: 0,
        battery_life_time: u32::MAX,
        battery_full_life_time: u32::MAX,
    };
    let ok = unsafe { GetSystemPowerStatus(&mut status) } != 0;
    if !ok {
        return false;
    }
    status.ac_line_status == 0 || (status.system_status_flag & 1) != 0
}

pub fn window_animations_on() -> bool {
    let mut on = windows::Win32::Foundation::BOOL(1);
    let asked = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(std::ptr::from_mut(&mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    asked.is_err() || on.as_bool()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorInfo {
    pub index: usize,
    pub label: String,
    pub is_primary: bool,
    pub rect: (i32, i32, i32, i32),
    pub hmon_raw: isize,
}

unsafe extern "system" fn enum_monitors_cb(
    hmon: windows::Win32::Graphics::Gdi::HMONITOR,
    _hdc: HDC,
    _lprc: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    use windows::Win32::Graphics::Gdi::MONITORINFOEXW;
    const MONITORINFOF_PRIMARY_FLAG: u32 = 1;

    let out = &mut *(lparam.0 as *mut Vec<(String, bool, (i32, i32, i32, i32), isize)>);
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmon, &mut mi.monitorInfo as *mut _).as_bool() {
        let is_primary = (mi.monitorInfo.dwFlags & MONITORINFOF_PRIMARY_FLAG) != 0;
        let rc = mi.monitorInfo.rcMonitor;
        let raw_dev = from_wide_slice(&mi.szDevice);
        let dev = raw_dev.strip_prefix(r"\\.\").unwrap_or(&raw_dev).to_string();
        let label = if is_primary {
            format!("{dev} (primary)")
        } else {
            dev
        };
        out.push((label, is_primary, (rc.left, rc.top, rc.right, rc.bottom), hmon.0 as isize));
    }
    TRUE
}

pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    use windows::Win32::Graphics::Gdi::EnumDisplayMonitors;
    let mut raw: Vec<(String, bool, (i32, i32, i32, i32), isize)> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_monitors_cb),
            LPARAM(&mut raw as *mut _ as isize),
        );
    }
    raw.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    raw.into_iter()
        .enumerate()
        .map(|(index, (label, is_primary, rect, hmon_raw))| MonitorInfo {
            index,
            label,
            is_primary,
            rect,
            hmon_raw,
        })
        .collect()
}

pub fn capture_monitor_thumbnail(
    rect: (i32, i32, i32, i32),
    max_w: u32,
    max_h: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, GetDC, GetDIBits, ReleaseDC,
        SelectObject, SetStretchBltMode, StretchBlt, HALFTONE, SRCCOPY,
    };

    let src_w = (rect.2 - rect.0).max(0) as u32;
    let src_h = (rect.3 - rect.1).max(0) as u32;
    if src_w == 0 || src_h == 0 || max_w == 0 || max_h == 0 {
        return None;
    }

    let scale = (max_w as f64 / src_w as f64)
        .min(max_h as f64 / src_h as f64)
        .min(1.0);
    let dst_w = ((src_w as f64 * scale).round() as u32).clamp(1, max_w);
    let dst_h = ((src_h as f64 * scale).round() as u32).clamp(1, max_h);

    struct ScreenDcGuard(HDC);
    impl Drop for ScreenDcGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = ReleaseDC(HWND::default(), self.0);
                }
            }
        }
    }

    struct MemDcGuard(HDC);
    impl Drop for MemDcGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = DeleteDC(self.0);
                }
            }
        }
    }

    struct GdiObjGuard(HGDIOBJ);
    impl Drop for GdiObjGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = DeleteObject(self.0);
                }
            }
        }
    }

    unsafe {
        let screen_dc = ScreenDcGuard(GetDC(HWND::default()));
        if screen_dc.0.is_invalid() {
            return None;
        }
        let mem_dc = MemDcGuard(CreateCompatibleDC(screen_dc.0));
        if mem_dc.0.is_invalid() {
            return None;
        }
        let bmp = CreateCompatibleBitmap(screen_dc.0, dst_w as i32, dst_h as i32);
        if bmp.is_invalid() {
            return None;
        }
        let _bmp_guard = GdiObjGuard(HGDIOBJ(bmp.0));

        let old_obj = SelectObject(mem_dc.0, HGDIOBJ(bmp.0));
        let _ = SetStretchBltMode(mem_dc.0, HALFTONE);
        let blt_ok = StretchBlt(
            mem_dc.0,
            0,
            0,
            dst_w as i32,
            dst_h as i32,
            screen_dc.0,
            rect.0,
            rect.1,
            src_w as i32,
            src_h as i32,
            SRCCOPY,
        )
        .as_bool();
        if !old_obj.is_invalid() {
            let _ = SelectObject(mem_dc.0, old_obj);
        }
        if !blt_ok {
            return None;
        }

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: dst_w as i32,
                biHeight: -(dst_h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut buf = vec![0_u8; (dst_w as usize) * (dst_h as usize) * 4];
        let lines = GetDIBits(
            mem_dc.0,
            bmp,
            0,
            dst_h,
            Some(buf.as_mut_ptr() as *mut _),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        if lines == 0 {
            return None;
        }
        for px in buf.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
            px[3] = 255;
        }
        Some((dst_w, dst_h, buf))
    }
}

pub fn logical_cpu_count() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
}

pub fn open_or_create_clip_updated_event() -> Option<isize> {
    auto_event("Local\\RewindClipUpdated")
}

pub fn hotkey_event(pause: bool, signal: bool) -> bool {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Threading::SetEvent;
    static PAUSE: std::sync::OnceLock<isize> = std::sync::OnceLock::new();
    static CLOSE: std::sync::OnceLock<isize> = std::sync::OnceLock::new();
    let (slot, name) = if pause {
        (&PAUSE, "Local\\RewindPausePad")
    } else {
        (&CLOSE, "Local\\RewindCloseUi")
    };
    let handle = *slot.get_or_init(|| auto_event(name).unwrap_or_default());
    if handle == 0 {
        return false;
    }
    if signal {
        unsafe { SetEvent(HANDLE(handle as *mut _)).is_ok() }
    } else {
        wait_clip_updated_event(handle, 0)
    }
}

fn auto_event(name: &str) -> Option<isize> {
    use windows::Win32::System::Threading::CreateEventW;
    let name = to_wide_null(name);
    unsafe {
        CreateEventW(None, false, false, PCWSTR(name.as_ptr()))
            .ok()
            .map(|h| h.0 as isize)
    }
}

pub fn signal_clip_updated_event() {
    use std::sync::OnceLock;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Threading::SetEvent;
    static EVT: OnceLock<isize> = OnceLock::new();
    let raw = *EVT.get_or_init(|| open_or_create_clip_updated_event().unwrap_or(0));
    if raw != 0 {
        unsafe {
            let _ = SetEvent(HANDLE(raw as *mut _));
        }
    }
}

pub fn wait_clip_updated_event(handle_raw: isize, timeout_ms: u32) -> bool {
    use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::WaitForSingleObject;
    if handle_raw == 0 {
        std::thread::sleep(std::time::Duration::from_millis(timeout_ms as u64));
        return false;
    }
    unsafe { WaitForSingleObject(HANDLE(handle_raw as *mut _), timeout_ms) == WAIT_OBJECT_0 }
}

pub struct MappedFile {
    base: *const u8,
    len: usize,
}

unsafe impl Send for MappedFile {}
unsafe impl Sync for MappedFile {}

impl MappedFile {
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| format!("open for mapping failed: {e}"))?;
        Self::of_file(&file)
    }

    pub fn of_file(file: &std::fs::File) -> Result<Self, String> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::System::Memory::{
            CreateFileMappingW, MapViewOfFile, FILE_MAP_READ, PAGE_READONLY,
        };

        let len = file
            .metadata()
            .map_err(|e| format!("stat for mapping failed: {e}"))?
            .len() as usize;
        if len == 0 {
            return Ok(Self { base: std::ptr::NonNull::dangling().as_ptr(), len });
        }
        unsafe {
            let mapping =
                CreateFileMappingW(HANDLE(file.as_raw_handle()), None, PAGE_READONLY, 0, 0, None)
                    .map_err(|e| format!("CreateFileMappingW failed: {e}"))?;
            let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
            let err = windows::core::Error::from_win32();
            let _ = CloseHandle(mapping);
            if view.Value.is_null() {
                return Err(format!("MapViewOfFile failed: {err}"));
            }
            Ok(Self { base: view.Value as *const u8, len })
        }
    }
}

impl std::ops::Deref for MappedFile {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.base, self.len) }
    }
}

impl Drop for MappedFile {
    fn drop(&mut self) {
        use windows::Win32::System::Memory::{UnmapViewOfFile, MEMORY_MAPPED_VIEW_ADDRESS};

        if self.len > 0 {
            unsafe {
                let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.base as *mut _ });
            }
        }
    }
}

pub fn primary_monitor_scale() -> f32 {
    let primary = unsafe {
        windows::Win32::Graphics::Gdi::MonitorFromPoint(
            windows::Win32::Foundation::POINT { x: 0, y: 0 },
            windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTOPRIMARY,
        )
    };
    query_monitor_dpi(primary) as f32 / 96.0
}

pub(crate) fn query_monitor_dpi(hmon: windows::Win32::Graphics::Gdi::HMONITOR) -> u32 {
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

pub fn work_area_near(corner: (i32, i32), size: (i32, i32)) -> Option<(f32, f32, f32, f32)> {
    use windows::Win32::Graphics::Gdi::MonitorFromRect;
    let window = RECT {
        left: corner.0,
        top: corner.1,
        right: corner.0.saturating_add(size.0),
        bottom: corner.1.saturating_add(size.1),
    };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let found = unsafe {
        GetMonitorInfoW(MonitorFromRect(&window, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool()
    };
    let work = mi.rcWork;
    found.then_some((work.left as f32, work.top as f32, work.right as f32, work.bottom as f32))
}

pub fn default_window_size(
    screen: (f32, f32),
    scale: f32,
    app_size_pct: u32,
    medal_theme: bool,
) -> (f32, f32) {
    let scale = scale.max(0.5);
    let mon_w = screen.0 / scale;
    let mon_h = screen.1 / scale;
    let zoom_pct = if medal_theme {
        100
    } else if app_size_pct == 0 {
        if mon_h >= 1600.0 {
            150
        } else if mon_h >= 1300.0 {
            125
        } else {
            100
        }
    } else {
        app_size_pct.clamp(100, 150)
    };
    let zoom = zoom_pct as f32 / 100.0;
    let max_w = (mon_w - 64.0).max(960.0);
    let max_h = (mon_h - 96.0).max(600.0);
    ((1280.0 * zoom).min(max_w), (800.0 * zoom).min(max_h))
}

pub fn restored_window_size(
    saved: Option<(i32, i32)>,
    screen: (f32, f32),
    scale: f32,
) -> Option<(f32, f32)> {
    let (w, h) = saved.filter(|&(w, h)| w > 961 || h > 601)?;
    let (w, h) = (w as f32, h as f32);
    if w >= screen.0 - 40.0 && h >= screen.1 - 60.0 {
        return None;
    }
    let (w, h) = (w / scale, h / scale);
    Some((w.clamp(960.0, 3840.0), h.clamp(600.0, 2160.0)))
}

pub fn restored_window_corner(
    saved: (i32, i32),
    size: (f32, f32),
    area: (f32, f32, f32, f32),
    scale: f32,
) -> Option<[f32; 2]> {
    let (x, y) = (saved.0 as f32 / scale, saved.1 as f32 / scale);
    let [left, top, right, bottom] = [area.0, area.1, area.2, area.3].map(|edge| edge / scale);
    if y < top || y + 46.0 > bottom || x + size.0 - 40.0 < left {
        return None;
    }
    Some([
        x.clamp(left, (right - size.0).max(left)),
        y.clamp(top, (bottom - size.1).max(top)),
    ])
}

pub fn raise_ui_thread_priority() {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
    };
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_lasting_switch_to_another_window_stops_the_activation() {
        let start = std::time::Instant::now();
        let at = |ms| start + std::time::Duration::from_millis(ms);
        let mut watch = SwitchWatch { from: 1, other: None };
        assert!(!watch.switched(3, 2, true, at(0)));
        assert!(!watch.switched(3, 2, true, at(300)));
        assert!(!watch.switched(1, 2, true, at(350)));
        assert!(!watch.switched(3, 2, true, at(500)));
        assert!(!watch.switched(4, 2, true, at(850)));
        assert!(!watch.switched(4, 2, true, at(1200)));
        assert!(watch.switched(4, 2, true, at(1250)));

        let mut closed = SwitchWatch { from: 1, other: None };
        assert!(!closed.switched(3, 2, false, at(0)));
        assert!(!closed.switched(3, 2, true, at(900)));
        assert!(!closed.switched(0, 2, true, at(950)));
        assert!(!closed.switched(2, 2, true, at(960)));
    }

    #[test]
    fn startup_command_line_quotes_daemon_path() {
        let path = Path::new(r"C:\Users\Test User\AppData\Local\Programs\Rewind\rewind-daemon.exe");
        assert_eq!(
            startup_command_line(path),
            "\"C:\\Users\\Test User\\AppData\\Local\\Programs\\Rewind\\rewind-daemon.exe\""
        );
    }

    #[test]
    fn mouse_buttons_can_be_hotkeys_but_never_left_or_right_click() {
        let names = [
            (0x04, ["Mouse 3", "Mouse3", "MButton", "Middle", "MB3", "m3"]),
            (0x05, ["Mouse 4", "Mouse4", "XButton1", "xbutton1", "MB4", "M4"]),
            (0x06, ["Mouse 5", "Mouse5", "XButton2", "mouse 5", "MB5", "M5"]),
        ];
        for (vk, names) in names {
            assert!(is_mouse_vk(vk));
            for name in names {
                assert_eq!(parse_hotkey_combo(name), Some((MOD_NOREPEAT.0, vk)), "{name}");
                let mods = MOD_NOREPEAT.0 | MOD_CONTROL.0 | MOD_SHIFT.0;
                assert_eq!(parse_hotkey_combo(&format!("Ctrl+Shift+{name}")), Some((mods, vk)), "{name}");
            }
        }
        for name in [
            "Mouse 1", "Mouse1", "MB1", "M1", "LButton", "VK_0x01", "Mouse 2", "Mouse2", "MB2", "M2", "RButton",
            "VK_0x02", "Ctrl+Mouse 1", "Mouse", "Mouse 6",
        ] {
            assert_eq!(parse_hotkey_combo(name), None, "{name}");
        }
        assert!([0, 1, 2, 3, 7, 0x77].iter().all(|vk| !is_mouse_vk(*vk)));
        assert_eq!(hotkey_display_label("Ctrl+Mouse 4"), "Ctrl+Mouse 4");
        for (vk, want) in [(0x04_u16, "Mouse 3"), (0x05, "Mouse 4"), (0x06, "Mouse 5")] {
            let tok = vk_to_token(vk).unwrap();
            assert_eq!(tok, want);
            assert_eq!(parse_hotkey_combo(&tok), Some((MOD_NOREPEAT.0, vk as u32)));
        }
    }

    #[test]
    fn a_left_or_right_modifier_is_a_hotkey_only_on_its_own() {
        for (vk, name) in SOLO_MODIFIERS {
            assert_eq!(parse_hotkey_combo(name), Some((MOD_NOREPEAT.0, vk as u32)));
            assert_eq!(parse_hotkey_combo(&name.to_lowercase()), Some((MOD_NOREPEAT.0, vk as u32)));
            assert_eq!(vk_to_token(vk).as_deref(), Some(name));
            assert_eq!(hotkey_display_label(name), name);
            assert_eq!(parse_hotkey_combo(&format!("Shift+{name}")), None);
        }
        for name in ["Ctrl", "Shift", "Alt", "Ctrl+Shift"] {
            assert_eq!(parse_hotkey_combo(name), None, "{name}");
        }
        assert_eq!(parse_hotkey_combo("Ctrl+F8"), Some((MOD_NOREPEAT.0 | MOD_CONTROL.0, VK_F8.0 as u32)));
    }

    #[test]
    fn choosing_a_hotkey_takes_a_lone_modifier_when_it_is_let_go() {
        let mut solo = SoloCapture::default();
        assert_eq!(solo.poll(&[], 1000), None);
        assert_eq!(solo.poll(&["LCtrl"], 1016), None);
        assert_eq!(solo.poll(&[], 1032), Some("LCtrl"));
        assert_eq!(solo.poll(&[], 1048), None);
        for down in [&["LCtrl"][..], &["LCtrl", "LShift"], &["LShift"]] {
            assert_eq!(solo.poll(down, 1100), None);
        }
        assert_eq!(solo.poll(&[], 1116), None);
        assert_eq!(solo.poll(&["LCtrl", "RAlt"], 1200), None);
        assert_eq!(solo.poll(&[], 1216), Some("RAlt"));
        assert_eq!(solo.poll(&["RShift"], 1300), None);
        assert_eq!(solo.poll(&[], 9000), None);
    }

    #[test]
    fn the_window_keeps_its_size_and_place_at_every_display_scale() {
        for (screen, scale) in [
            ((1920.0, 1080.0), 1.0),
            ((2560.0, 1440.0), 1.0),
            ((2560.0, 1440.0), 1.25),
            ((2560.0, 1440.0), 1.5),
            ((3840.0, 2160.0), 2.0),
        ] {
            let area = (0.0, 0.0, screen.0, screen.1 - 48.0 * scale);
            let first = ((1280.0 * scale) as i32, (800.0 * scale) as i32);
            let place = (200, 40);
            let (mut size, mut corner) = (first, place);
            for start in 0..5 {
                let points = restored_window_size(Some(size), screen, scale).unwrap();
                let at = restored_window_corner(corner, points, area, scale).unwrap();
                size = ((points.0 * scale) as i32, (points.1 * scale) as i32);
                corner = ((at[0] * scale) as i32, (at[1] * scale) as i32);
                assert_eq!((size, corner), (first, place), "{screen:?} at {scale}, start {start}");
            }
            let points = restored_window_size(Some(first), screen, scale).unwrap();
            let far = restored_window_corner((5000, 40), points, area, scale).unwrap();
            assert!((far[0] + points.0) * scale <= screen.0 + 1.0, "{screen:?} at {scale}: {far:?}");
        }
        assert_eq!(restored_window_size(None, (2560.0, 1440.0), 1.25), None);
        assert_eq!(restored_window_size(Some((960, 600)), (2560.0, 1440.0), 1.25), None);
        assert_eq!(restored_window_size(Some((2560, 1400)), (2560.0, 1440.0), 1.25), None);
    }

    #[test]
    fn a_saved_window_is_put_back_on_the_monitor_it_was_on() {
        use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HMONITOR};
        unsafe extern "system" fn keep(m: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(m, &mut mi).as_bool() {
                (*(list.0 as *mut Vec<RECT>)).push(mi.rcWork);
            }
            true.into()
        }
        let mut monitors: Vec<RECT> = Vec::new();
        let list = LPARAM(&mut monitors as *mut Vec<RECT> as isize);
        let _ = unsafe { EnumDisplayMonitors(None, None, Some(keep), list) };
        for work in monitors {
            let area = work_area_near((work.left + 50, work.top + 50), (800, 500));
            let wanted = (work.left as f32, work.top as f32, work.right as f32, work.bottom as f32);
            assert_eq!(area, Some(wanted));
        }
        let left_monitor = (-1920.0, 0.0, 0.0, 1040.0);
        assert_eq!(
            restored_window_corner((-1500, 100), (1200.0, 700.0), left_monitor, 1.0),
            Some([-1500.0, 100.0])
        );
    }

    #[test]
    fn default_window_size_scales_with_auto_zoom_and_fits_monitor() {
        assert_eq!(default_window_size((1920.0, 1080.0), 1.0, 0, false), (1280.0, 800.0));
        assert_eq!(default_window_size((2560.0, 1440.0), 1.0, 0, false), (1600.0, 1000.0));
        assert_eq!(default_window_size((3840.0, 2160.0), 1.0, 0, false), (1920.0, 1200.0));
        assert_eq!(default_window_size((3840.0, 2160.0), 1.5, 0, false), (1600.0, 1000.0));
        assert_eq!(default_window_size((3840.0, 2160.0), 2.0, 0, false), (1280.0, 800.0));
        assert_eq!(default_window_size((3840.0, 2160.0), 1.0, 0, true), (1280.0, 800.0));
        assert_eq!(default_window_size((1920.0, 1080.0), 1.0, 150, false), (1856.0, 984.0));
    }

    #[test]
    fn a_normal_build_is_not_a_store_package() {
        assert!(!is_packaged());
        assert_eq!(package_local_state_dir(), None);
    }

    #[test]
    fn windows_decides_whether_startup_is_on() {
        for on in [StartupTaskState::Enabled, StartupTaskState::EnabledByPolicy] {
            assert!(startup_state_is_on(on));
            assert_eq!(startup_enable_result(on), Ok(()));
        }
        assert!(startup_enable_result(StartupTaskState::DisabledByUser).unwrap_err().contains("Task Manager"));
        assert!(startup_enable_result(StartupTaskState::DisabledByPolicy).is_err());
        assert!(startup_enable_result(StartupTaskState::Disabled).is_err());
    }

    #[test]
    fn a_program_starts_with_the_package_setting() {
        assert!(spawn_inside_package(&system_exe("where.exe")).unwrap() > 0);
        assert!(spawn_inside_package(Path::new(r"C:\no such folder\rewind-daemon.exe")).is_err());
    }
}
