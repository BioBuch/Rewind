use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::core::PWSTR;
use windows::Win32::Foundation::{BOOL, CloseHandle, FILETIME, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowLongW,
    GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindow,
    IsWindowVisible, EVENT_SYSTEM_FOREGROUND, GWL_EXSTYLE, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WS_EX_TOOLWINDOW,
};

static FOREGROUND_CHANGED: AtomicBool = AtomicBool::new(true);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedGame {
    pub hwnd: isize,
    pub exe_name: String,
    pub display_name: String,
}

pub struct ForegroundHookGuard {
    hook: HWINEVENTHOOK,
}

impl Drop for ForegroundHookGuard {
    fn drop(&mut self) {
        if !self.hook.is_invalid() {
            unsafe {
                let _ = UnhookWinEvent(self.hook);
            }
        }
    }
}

unsafe extern "system" fn foreground_win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _id_event_thread: u32,
    _dwms_event_time: u32,
) {
    FOREGROUND_CHANGED.store(true, Ordering::Release);
}

pub fn install_foreground_hook() -> Option<ForegroundHookGuard> {
    let hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(foreground_win_event_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
    if hook.is_invalid() {
        None
    } else {
        FOREGROUND_CHANGED.store(true, Ordering::Release);
        Some(ForegroundHookGuard { hook })
    }
}

pub fn take_foreground_changed() -> bool {
    FOREGROUND_CHANGED.swap(false, Ordering::AcqRel)
}

pub fn detect_foreground_game(
    custom_games: &[String],
    ignored_games: &[String],
) -> Option<DetectedGame> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let title = read_window_title(hwnd);
        let class_name = read_window_class(hwnd);
        let is_fullscreen = is_window_fullscreen(hwnd);
        let fg_exe = window_exe_name(hwnd.0 as isize);
        if let Some(dg) = detect_window(
            hwnd.0 as isize,
            fg_exe.as_deref(),
            &class_name,
            &title,
            is_fullscreen,
            custom_games,
            ignored_games,
        ) {
            return Some(dg);
        }
        if !ignored_games
            .iter()
            .any(|e| e.to_ascii_lowercase().contains("roblox"))
            && (crate::win_ffi::is_hwnd_process_exe(hwnd, "RobloxPlayerBeta.exe")
                || crate::win_ffi::is_hwnd_process_exe(hwnd, "RobloxPlayer.exe"))
        {
            return Some(DetectedGame {
                hwnd: hwnd.0 as isize,
                exe_name: "RobloxPlayerBeta.exe".to_owned(),
                display_name: "Roblox".to_owned(),
            });
        }
        None
    }
}

fn is_own_exe(exe: &str) -> bool {
    let exe = exe.to_ascii_lowercase();
    matches!(
        exe.as_str(),
        "rewind.exe" | "rewind-daemon.exe" | "rewind-snip.exe" | "rewind-uninstall.exe"
    ) || exe.starts_with("rewind-setup")
}

fn is_shell_exe(exe: &str) -> bool {
    matches!(
        exe.to_ascii_lowercase().as_str(),
        "explorer.exe"
            | "applicationframehost.exe"
            | "textinputhost.exe"
            | "shellexperiencehost.exe"
            | "shellhost.exe"
            | "startmenuexperiencehost.exe"
            | "searchhost.exe"
            | "lockapp.exe"
            | "screenclippinghost.exe"
            | "snippingtool.exe"
            | "systemsettings.exe"
            | "nvidia overlay.exe"
            | "gamebar.exe"
            | "gamebarftserver.exe"
            | "steamwebhelper.exe"
            | "widgets.exe"
            | "phoneexperiencehost.exe"
            | "crossdeviceresume.exe"
            | "securityhealthsystray.exe"
            | "taskmgr.exe"
    )
}

fn is_non_game_exe(exe: &str) -> bool {
    matches!(
        exe.to_ascii_lowercase().as_str(),
        "chrome.exe"
            | "msedge.exe"
            | "firefox.exe"
            | "brave.exe"
            | "opera.exe"
            | "opera_gx.exe"
            | "vivaldi.exe"
            | "zen.exe"
            | "arc.exe"
            | "waterfox.exe"
            | "librewolf.exe"
            | "discord.exe"
            | "discordptb.exe"
            | "discordcanary.exe"
            | "vesktop.exe"
            | "spotify.exe"
            | "vlc.exe"
            | "mpv.exe"
            | "mpc-hc64.exe"
            | "mpc-be64.exe"
            | "wmplayer.exe"
            | "microsoft.photos.exe"
            | "video.ui.exe"
            | "notepad.exe"
            | "notepad++.exe"
            | "code.exe"
            | "devenv.exe"
            | "cmd.exe"
            | "powershell.exe"
            | "pwsh.exe"
            | "windowsterminal.exe"
            | "files.exe"
            | "everything.exe"
            | "7zfm.exe"
            | "winrar.exe"
            | "steam.exe"
            | "epicgameslauncher.exe"
            | "riotclientux.exe"
            | "riotclientservices.exe"
            | "battle.net.exe"
            | "eadesktop.exe"
            | "upc.exe"
            | "obs64.exe"
            | "medal.exe"
    )
}

fn detect_window(
    hwnd: isize,
    exe: Option<&str>,
    class_name: &str,
    title: &str,
    is_fullscreen: bool,
    custom_games: &[String],
    ignored_games: &[String],
) -> Option<DetectedGame> {
    if exe.is_some_and(|e| is_own_exe(e) || is_shell_exe(e)) {
        return None;
    }
    if let Some(exe) = exe {
        if ignored_games
            .iter()
            .any(|e| entry_matches_window(e, exe, exe))
        {
            return None;
        }
        if let Some(entry) = custom_games
            .iter()
            .find(|e| entry_matches_window(e, exe, exe))
        {
            return Some(DetectedGame {
                hwnd,
                exe_name: exe.to_owned(),
                display_name: if title.trim().is_empty() {
                    clean_display_name(entry)
                } else {
                    clean_display_name(exe)
                },
            });
        }
        if is_non_game_exe(exe) {
            return None;
        }
    }
    if let Some(mut dg) = classify_game_window(
        hwnd,
        class_name,
        title,
        is_fullscreen,
        custom_games,
        ignored_games,
    ) {
        if let Some(exe) = exe {
            dg.exe_name = exe.to_owned();
        }
        return Some(dg);
    }
    None
}

pub fn window_exe_name(hwnd: isize) -> Option<String> {
    let hwnd = HWND(hwnd as *mut _);
    let mut pid: u32 = 0;
    unsafe {
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let exe = resolve_pid_exe_name(pid)?;
        if exe.eq_ignore_ascii_case("applicationframehost.exe") {
            resolve_uwp_child_exe(hwnd, pid)
        } else {
            Some(exe)
        }
    }
}

pub fn window_of_exe(exe: &str) -> Option<isize> {
    enumerate_running_window_apps()
        .into_iter()
        .find(|app| app.exe_name.eq_ignore_ascii_case(exe))
        .map(|app| app.hwnd)
}

pub fn is_window_alive(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe { IsWindow(HWND(hwnd as *mut _)).as_bool() }
}

pub fn is_window_foreground(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe { GetForegroundWindow().0 as isize == hwnd }
}

pub fn fills_its_monitor(hwnd: isize) -> bool {
    hwnd != 0 && unsafe { is_window_fullscreen(HWND(hwnd as *mut _)) }
}

pub fn capture_mode_token(hwnd: Option<isize>) -> i32 {
    let Some(h) = hwnd else { return 0 };
    if !is_window_alive(h) {
        return 0;
    }
    2
}

pub fn monitor_for_hwnd(hwnd: isize) -> Option<HMONITOR> {
    if hwnd == 0 {
        return None;
    }
    unsafe {
        let w = HWND(hwnd as *mut _);
        if !IsWindow(w).as_bool() {
            return None;
        }
        let hmon = MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST);
        if hmon.is_invalid() {
            None
        } else {
            Some(hmon)
        }
    }
}

pub fn window_client_or_monitor_size(hwnd: isize) -> Option<(u32, u32)> {
    let hmon = monitor_for_hwnd(hwnd)?;
    unsafe {
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            let mw = (mi.rcMonitor.right - mi.rcMonitor.left).max(0) as u32;
            let mh = (mi.rcMonitor.bottom - mi.rcMonitor.top).max(0) as u32;
            if mw > 0 && mh > 0 {
                return Some((mw, mh));
            }
        }
    }
    None
}

unsafe fn read_window_title(hwnd: HWND) -> String {
    let mut buf = [0_u16; 256];
    let len = GetWindowTextW(hwnd, &mut buf);
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

unsafe fn read_window_class(hwnd: HWND) -> String {
    let mut buf = [0_u16; 256];
    let len = GetClassNameW(hwnd, &mut buf);
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

unsafe fn is_window_fullscreen(hwnd: HWND) -> bool {
    if !windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd).as_bool()
        || windows::Win32::UI::WindowsAndMessaging::IsIconic(hwnd).as_bool()
    {
        return false;
    }
    let mut w_rect = RECT::default();
    if GetWindowRect(hwnd, &mut w_rect).is_err() {
        return false;
    }
    let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(mon, &mut mi).as_bool() {
        return false;
    }
    let w = w_rect.right - w_rect.left;
    let h = w_rect.bottom - w_rect.top;
    let mw = mi.rcMonitor.right - mi.rcMonitor.left;
    let mh = mi.rcMonitor.bottom - mi.rcMonitor.top;
    w >= mw && h >= mh && mw > 0 && mh > 0
}

pub fn normalize_game_entry(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.contains('\\') || trimmed.contains('/') {
        if let Some(name) = std::path::Path::new(trimmed).file_name() {
            return name.to_string_lossy().trim().to_owned();
        }
    }
    trimmed.to_owned()
}

fn clean_display_name(entry: &str) -> String {
    let norm = normalize_game_entry(entry);
    let mut base = norm.clone();
    for ext in [".exe", ".EXE"] {
        if base.ends_with(ext) {
            base.truncate(base.len() - ext.len());
            break;
        }
    }
    let lower = base.to_ascii_lowercase();
    for suffix in ["-win64-shipping", "_win64_shipping", "-shipping", "_shipping", "-win64", "_win64"] {
        if lower.ends_with(suffix) {
            base.truncate(base.len() - suffix.len());
            break;
        }
    }
    let spaced: String = base
        .replace(['-', '_'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let picked = if spaced.is_empty() { norm } else { spaced };
    picked.chars().take(36).collect()
}

fn normalize_match_token(raw: &str) -> String {
    let mut s = normalize_game_entry(raw).to_ascii_lowercase();
    if let Some(stripped) = s.strip_suffix(".exe") {
        s = stripped.to_owned();
    }
    for suffix in ["-win64-shipping", "_win64_shipping", "-shipping", "_shipping", "-win64", "_win64"] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            s = stripped.to_owned();
            break;
        }
    }
    s.chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

fn entry_matches_window(entry: &str, class_name: &str, window_title: &str) -> bool {
    let tok = normalize_match_token(entry);
    if tok.len() < 2 {
        return false;
    }
    let tok_title = normalize_match_token(window_title);
    let tok_class = normalize_match_token(class_name);
    if (!tok_title.is_empty() && tok_title.contains(&tok))
        || (!tok_class.is_empty() && tok_class.contains(&tok))
    {
        return true;
    }
    for suffix in ["client", "application", "launcher", "game"] {
        if let Some(stem) = tok.strip_suffix(suffix) {
            if stem.len() >= 4
                && ((!tok_title.is_empty() && tok_title.contains(stem))
                    || (!tok_class.is_empty() && tok_class.contains(stem)))
            {
                return true;
            }
        }
    }
    false
}

pub fn classify_game_window(
    hwnd: isize,
    class_name: &str,
    window_title: &str,
    is_fullscreen: bool,
    custom_games: &[String],
    ignored_games: &[String],
) -> Option<DetectedGame> {
    let title = window_title.trim();
    let lower_title = title.to_ascii_lowercase();
    if title.is_empty() {
        return None;
    }

    const SHELL_CLASSES: [&str; 8] = [
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "XamlExplorerHostIslandWindow",
        "MultitaskingViewFrame",
        "ForegroundStaging",
        "TaskSwitcherWnd",
    ];
    if SHELL_CLASSES.contains(&class_name) {
        return None;
    }

    if ignored_games
        .iter()
        .any(|e| entry_matches_window(e, class_name, title))
    {
        return None;
    }

    if lower_title == "rewind"
        || lower_title == "rewind setup"
        || lower_title == "rewind capture daemon"
        || lower_title == "rewind snip"
    {
        return None;
    }

    const NON_GAME_CLASSES: [&str; 9] = [
        "CabinetWClass",
        "ExploreWClass",
        "#32770",
        "Notepad",
        "ConsoleWindowClass",
        "CASCADIA_HOSTING_WINDOW_CLASS",
        "Chrome_WidgetWin_1",
        "MozillaWindowClass",
        "TaskManagerWindow",
    ];
    let is_uwp_frame = matches!(
        class_name,
        "ApplicationFrameWindow" | "Windows.UI.Core.CoreWindow"
    );
    if NON_GAME_CLASSES.contains(&class_name) && lower_title != "roblox" {
        return None;
    }

    if let Some(entry) = custom_games
        .iter()
        .find(|e| entry_matches_window(e, class_name, title))
    {
        return Some(DetectedGame {
            hwnd,
            exe_name: normalize_game_entry(entry),
            display_name: clean_display_name(entry),
        });
    }

    const NON_GAME_TITLES: [&str; 10] = [
        "visual studio",
        "antigravity",
        "discord",
        "spotify",
        "epic games launcher",
        "riot client",
        "obs studio",
        "bloxstrap",
        "fishstrap",
        "microsoft store",
    ];
    if lower_title == "steam" || NON_GAME_TITLES.iter().any(|t| lower_title.contains(t)) {
        return None;
    }

    const KNOWN: [(&str, &str); 15] = [
        ("valorant", "Valorant"),
        ("fortnite", "Fortnite"),
        ("counter-strike 2", "CS2"),
        ("minecraft", "Minecraft"),
        ("spider-man", "Spider-Man"),
        ("rocket league", "Rocket League"),
        ("apex legends", "Apex Legends"),
        ("overwatch", "Overwatch 2"),
        ("league of legends", "League of Legends"),
        ("grand theft auto v", "GTA V"),
        ("gta v", "GTA V"),
        ("fivem", "FiveM"),
        ("elden ring", "Elden Ring"),
        ("cyberpunk 2077", "Cyberpunk 2077"),
        ("roblox", "Roblox"),
    ];
    let known = KNOWN
        .iter()
        .find(|(needle, _)| lower_title.contains(needle))
        .map(|(_, name)| (*name).to_owned());

    if is_uwp_frame && known.is_none() {
        return None;
    }

    const ENGINE_CLASSES: [&str; 10] = [
        "UnrealWindow",
        "UnityWndClass",
        "RiotWindowClass",
        "Valve001",
        "SDL_app",
        "GLFW30",
        "CryENGINE",
        "LWJGL",
        "WINDOWSCLIENT",
        "grcWindow",
    ];
    let engine = ENGINE_CLASSES
        .iter()
        .any(|c| c.eq_ignore_ascii_case(class_name));

    let display = match known {
        Some(name) => name,
        None if engine || is_fullscreen => {
            if title.len() <= 36 {
                title.to_owned()
            } else {
                title.chars().take(36).collect()
            }
        }
        None => return None,
    };

    Some(DetectedGame {
        hwnd,
        exe_name: class_name.to_owned(),
        display_name: display,
    })
}

pub fn resolve_pid_exe_name(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0_u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        let base = std::path::Path::new(&full)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&full)
            .trim();
        if base.is_empty() {
            None
        } else {
            Some(base.to_owned())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningWindowApp {
    pub hwnd: isize,
    pub exe_name: String,
    pub window_title: String,
    pub is_fullscreen: bool,
}

struct UwpChildLookup {
    parent_pid: u32,
    child_exe: Option<String>,
}

unsafe extern "system" fn find_uwp_child_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let lookup = &mut *(lparam.0 as *mut UwpChildLookup);
    let mut child_pid: u32 = 0;
    let _ = GetWindowThreadProcessId(hwnd, Some(&mut child_pid));
    if child_pid != 0 && child_pid != lookup.parent_pid {
        if let Some(exe) = resolve_pid_exe_name(child_pid) {
            if !exe.eq_ignore_ascii_case("applicationframehost.exe") {
                lookup.child_exe = Some(exe);
                return BOOL(0);
            }
        }
    }
    BOOL(1)
}

unsafe fn resolve_uwp_child_exe(hwnd: HWND, parent_pid: u32) -> Option<String> {
    let mut lookup = UwpChildLookup {
        parent_pid,
        child_exe: None,
    };
    let _ = EnumChildWindows(
        hwnd,
        Some(find_uwp_child_proc),
        LPARAM((&mut lookup as *mut UwpChildLookup) as isize),
    );
    lookup.child_exe
}

pub fn enumerate_running_window_apps() -> Vec<RunningWindowApp> {
    const DWMWA_CLOAKED: u32 = 14;

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmGetWindowAttribute(
            hwnd: HWND,
            dwattribute: u32,
            pvattribute: *mut std::ffi::c_void,
            cbattribute: u32,
        ) -> i32;
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if !IsWindowVisible(hwnd).as_bool() || GetWindowTextLengthW(hwnd) <= 0 {
            return BOOL(1);
        }
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
            return BOOL(1);
        }
        let mut cloaked: u32 = 0;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        ) == 0
            && cloaked != 0
        {
            return BOOL(1);
        }

        let class_name = read_window_class(hwnd);
        if matches!(
            class_name.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "TaskManagerWindow"
        ) {
            return BOOL(1);
        }

        let mut pid: u32 = 0;
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return BOOL(1);
        }
        let Some(mut exe) = resolve_pid_exe_name(pid) else {
            return BOOL(1);
        };
        if exe.eq_ignore_ascii_case("applicationframehost.exe") {
            let Some(child_exe) = resolve_uwp_child_exe(hwnd, pid) else {
                return BOOL(1);
            };
            exe = child_exe;
        }

        if is_own_exe(&exe) || is_shell_exe(&exe) {
            return BOOL(1);
        }

        let title = read_window_title(hwnd);
        let title_clean = if title.trim().is_empty() {
            exe.clone()
        } else {
            title.trim().to_owned()
        };
        let is_fs = is_window_fullscreen(hwnd);

        let list = &mut *(lparam.0 as *mut Vec<RunningWindowApp>);
        if let Some(existing) = list
            .iter_mut()
            .find(|item| item.exe_name.eq_ignore_ascii_case(&exe))
        {
            if (is_fs && !existing.is_fullscreen)
                || title_clean.len() > existing.window_title.len()
            {
                existing.window_title = title_clean;
                existing.is_fullscreen |= is_fs;
            }
        } else {
            list.push(RunningWindowApp {
                hwnd: hwnd.0 as isize,
                exe_name: exe,
                window_title: title_clean,
                is_fullscreen: is_fs,
            });
        }
        BOOL(1)
    }

    let mut apps: Vec<RunningWindowApp> = Vec::new();
    unsafe {
        let _ = EnumWindows(
            Some(enum_proc),
            LPARAM((&mut apps as *mut Vec<RunningWindowApp>) as isize),
        );
    }
    apps.sort_by(|a, b| {
        b.is_fullscreen
            .cmp(&a.is_fullscreen)
            .then_with(|| {
                a.window_title
                    .to_ascii_lowercase()
                    .cmp(&b.window_title.to_ascii_lowercase())
            })
    });
    apps
}

fn process_created(pid: u32) -> Option<u64> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
        let read = GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user);
        let _ = CloseHandle(process);
        read.ok()?;
        Some((created.dwHighDateTime as u64) << 32 | created.dwLowDateTime as u64)
    }
}

fn verified_ancestors(
    table: &HashMap<u32, (u32, String)>,
    pid: u32,
    created: impl Fn(u32) -> Option<u64>,
) -> Vec<u32> {
    let mut found = Vec::new();
    let mut child = pid;
    let mut child_created = created(pid);
    while found.len() < 16 {
        let parent = table.get(&child).map_or(0, |(parent, _)| *parent);
        if parent == 0 || parent == pid || found.contains(&parent) || !table.contains_key(&parent) {
            break;
        }
        let parent_created = created(parent);
        let older = parent_created.zip(child_created).is_some_and(|(parent, child)| parent <= child);
        if !older {
            break;
        }
        found.push(parent);
        (child, child_created) = (parent, parent_created);
    }
    found
}

pub fn build_process_tree_roots(pids: &[u32]) -> Vec<(u32, String, u32, Vec<u32>)> {
    if pids.is_empty() {
        return Vec::new();
    }
    let mut table: HashMap<u32, (u32, String)> = HashMap::new();
    unsafe {
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snap, &mut entry).is_ok() {
                loop {
                    let nul = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let exe = String::from_utf16_lossy(&entry.szExeFile[..nul]);
                    table.insert(entry.th32ProcessID, (entry.th32ParentProcessID, exe));
                    if Process32NextW(snap, &mut entry).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }
    }

    let mut out = Vec::with_capacity(pids.len());
    for &pid in pids {
        let exe_opt = resolve_pid_exe_name(pid)
            .or_else(|| table.get(&pid).map(|(_, e)| e.clone()).filter(|s| !s.is_empty()));
        let Some(exe) = exe_opt else {
            continue;
        };
        let mut root = pid;
        let mut cur = pid;
        for _ in 0..16 {
            let Some(&(ppid, _)) = table.get(&cur) else {
                break;
            };
            if ppid == 0 || ppid == cur {
                break;
            }
            let same_exe = table
                .get(&ppid)
                .is_some_and(|(_, pexe)| pexe.eq_ignore_ascii_case(&exe));
            if !same_exe {
                break;
            }
            root = ppid;
            cur = ppid;
        }
        out.push((pid, exe, root, verified_ancestors(&table, root, process_created)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reused_process_id_is_never_taken_for_a_parent() {
        let table: HashMap<u32, (u32, String)> = [(4, 0), (10, 4), (20, 10), (30, 20), (40, 99), (50, 51), (51, 50)]
            .into_iter()
            .map(|(pid, parent)| (pid, (parent, String::new())))
            .collect();
        let started = |times: &'static [(u32, u64)]| {
            move |pid| times.iter().find(|t| t.0 == pid).map(|t| t.1)
        };
        let real = started(&[(4, 1), (10, 100), (20, 200), (30, 200)]);
        assert_eq!(verified_ancestors(&table, 30, real), [20, 10, 4]);
        let reused = started(&[(4, 1), (10, 900), (20, 200), (30, 300)]);
        assert_eq!(verified_ancestors(&table, 30, reused), [20]);
        let hidden = started(&[(4, 1), (10, 100), (30, 300)]);
        assert_eq!(verified_ancestors(&table, 30, hidden), [0_u32; 0]);
        assert_eq!(verified_ancestors(&table, 40, |_| Some(1)), [0_u32; 0]);
        assert_eq!(verified_ancestors(&table, 50, |_| Some(1)), [51]);
    }

    #[test]
    fn the_start_time_of_a_running_process_is_readable() {
        assert!(process_created(std::process::id()).is_some_and(|created| created > 0));
    }

    #[test]
    fn fivem_detected_even_without_fullscreen_rect_match() {
        let dg = classify_game_window(
            1234,
            "grcWindow",
            "FiveM® by Cfx.re - Test Server",
            false,
            &[],
            &[],
        );
        assert!(dg.is_some());
        assert_eq!(dg.unwrap().display_name, "FiveM");
    }

    #[test]
    fn rewinds_own_windows_are_never_a_game() {
        for exe in [
            "rewind.exe",
            "Rewind-Daemon.exe",
            "rewind-snip.exe",
            "Rewind-Setup.exe",
            "Rewind-Setup-x64 (1).exe",
            "Rewind-Uninstall.exe",
        ] {
            let seen = detect_window(1, Some(exe), "AnyClass", "Any Title", true, &[], &[]);
            assert_eq!(seen, None, "{exe}");
        }
        let snip = |exe| detect_window(1, exe, "RewindSnipOverlayClass", "Rewind Snip", true, &[], &[]);
        assert_eq!(snip(Some("rewind-snip.exe")), None);
        assert_eq!(snip(None), None);
        let game = detect_window(1, Some("RewindTime.exe"), "UnityWndClass", "Rewind Time", true, &[], &[]);
        assert_eq!(game.unwrap().display_name, "Rewind Time");
    }

    #[test]
    fn the_alt_tab_switcher_and_other_windows_screens_are_never_a_game() {
        let custom = ["explorer".to_owned(), "Task Switching".to_owned()];
        for title in ["Task Switching", "Programmumschaltung", "Valorant"] {
            let seen = |exe, class, custom: &[String]| detect_window(1, exe, class, title, true, custom, &[]);
            assert_eq!(seen(Some("Explorer.EXE"), "XamlExplorerHostIslandWindow", &[]), None, "{title}");
            assert_eq!(seen(Some("explorer.exe"), "SomeNewShellClass", &custom), None, "{title}");
            for class in ["XamlExplorerHostIslandWindow", "MultitaskingViewFrame", "ForegroundStaging", "TaskSwitcherWnd"] {
                assert_eq!(seen(None, class, &custom), None, "{title} {class}");
            }
        }
        for exe in ["ShellHost.exe", "SearchHost.exe", "LockApp.exe", "ScreenClippingHost.exe", "steamwebhelper.exe"] {
            assert_eq!(detect_window(1, Some(exe), "SDL_app", "Some Screen", true, &[], &[]), None, "{exe}");
        }
        for exe in [Some("ExplorerQuest.exe"), Some("NewGame.exe"), None] {
            let game = detect_window(1, exe, "UnknownEngine", "New Game", true, &[], &[]);
            assert_eq!(game.unwrap().display_name, "New Game", "{exe:?}");
        }
        let custom = detect_window(1, Some("Odd.exe"), "OddClass", "Odd", false, &["Odd.exe".to_owned()], &[]);
        assert!(custom.is_some());
    }

    #[test]
    fn uwp_games_respect_known_custom_and_ignore_rules() {
        let bedrock = detect_window(
            10,
            Some("Minecraft.Windows.exe"),
            "ApplicationFrameWindow",
            "Minecraft",
            true,
            &[],
            &[],
        );
        assert_eq!(bedrock.as_ref().map(|g| g.display_name.as_str()), Some("Minecraft"));
        assert_eq!(
            bedrock.as_ref().map(|g| g.exe_name.as_str()),
            Some("Minecraft.Windows.exe")
        );

        let ignored = detect_window(
            10,
            Some("Minecraft.Windows.exe"),
            "ApplicationFrameWindow",
            "Minecraft",
            true,
            &[],
            &["Minecraft.Windows.exe".to_owned()],
        );
        assert_eq!(ignored, None);

        let custom = detect_window(
            11,
            Some("ForzaHorizon5.exe"),
            "ApplicationFrameWindow",
            "Forza Horizon 5",
            true,
            &["ForzaHorizon5.exe".to_owned()],
            &[],
        );
        assert!(custom.is_some());

        let calc = detect_window(
            12,
            Some("CalculatorApp.exe"),
            "ApplicationFrameWindow",
            "Calculator",
            true,
            &[],
            &[],
        );
        assert_eq!(calc, None);

        let store = detect_window(
            13,
            Some("WinStore.App.exe"),
            "ApplicationFrameWindow",
            "Minecraft - Microsoft Store",
            true,
            &[],
            &[],
        );
        assert_eq!(store, None);

        let chrome = detect_window(
            14,
            Some("chrome.exe"),
            "Chrome_WidgetWin_1",
            "Minecraft - YouTube - Google Chrome",
            true,
            &[],
            &[],
        );
        assert_eq!(chrome, None);
    }

    #[test]
    fn folders_browsers_and_media_players_never_trigger_false_game_pickups() {
        let custom = vec!["Valorant".to_owned(), "CS2".to_owned()];
        for (exe, class_name, title, fullscreen) in [
            (Some("explorer.exe"), "CabinetWClass", "CS2", false),
            (None, "CabinetWClass", "Valorant", false),
            (None, "ExploreWClass", "Counter-Strike 2", false),
            (Some("Files.exe"), "WinUIDesktopWin32WindowClass", "Valorant", false),
            (Some("vlc.exe"), "Qt5QWindowIcon", "Counter-Strike 2.mp4 - VLC", true),
            (Some("Discord.exe"), "Chrome_WidgetWin_1", "CS2 - Discord", false),
            (Some("firefox.exe"), "MozillaWindowClass", "Valorant", true),
            (Some("notepad.exe"), "Notepad", "Valorant.txt", false),
        ] {
            assert_eq!(
                detect_window(99, exe, class_name, title, fullscreen, &custom, &[]),
                None,
                "false pickup for exe={exe:?} class={class_name} title={title}"
            );
        }
        assert!(detect_window(
            100,
            Some("cs2.exe"),
            "SDL_app",
            "Counter-Strike 2",
            true,
            &custom,
            &[],
        )
        .is_some());
    }
}
