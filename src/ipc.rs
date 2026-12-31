use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_ACCESS_DENIED, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_FLAGS_AND_ATTRIBUTES,
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
    FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
    WaitNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, OpenMutexW, OpenProcess, OpenProcessToken,
    QueryFullProcessImageNameW, WaitForSingleObject, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, SYNCHRONIZATION_ACCESS_RIGHTS,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

use crate::capture::HardwareInfo;
use crate::config::{AppConfig, VideoCodec};
use crate::library::{ClipMarker, ClipRecord, ExternalClipSource};
use crate::win_ffi::to_wide_null;

pub const PIPE_NAME: &str = r"\\.\pipe\RewindCaptureDaemonPipe";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonEvent {
    pub message: String,
    pub unix_secs: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EncoderFpsState {
    Reduced,
    Kept,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncoderFpsStatus {
    pub state: EncoderFpsState,
    pub episode: u64,
    pub requested_fps: u32,
    pub active_fps: u32,
    pub retry_in_secs: Option<u32>,
    pub codec: VideoCodec,
    pub can_try_h264: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonSnapshot {
    pub config: AppConfig,
    pub hardware: HardwareInfo,
    pub replay_on: bool,
    pub capture_active: bool,
    pub active_game: Option<String>,
    pub manual_source: Option<String>,
    pub ring_buffer_bytes: usize,
    pub clips: Vec<ClipRecord>,
    pub used_storage_bytes: u64,
    pub audio_outputs: Vec<String>,
    pub audio_inputs: Vec<String>,
    pub recent_events: Vec<DaemonEvent>,
    pub pending_undo_clip_id: Option<i64>,
    pub daemon_ram_mb: f32,
    #[serde(default)]
    pub clip_flash_counter: u64,
    #[serde(default)]
    pub auto_close_ui_counter: u64,
    #[serde(default)]
    pub daemon_pid: u32,
    #[serde(default)]
    pub daemon_version: String,
    #[serde(default)]
    pub recording_active: bool,
    #[serde(default)]
    pub recording_elapsed_secs: u64,
    #[serde(default)]
    pub recording_target_name: Option<String>,
    #[serde(default)]
    pub active_audio_apps: Vec<String>,
    #[serde(default)]
    pub voice_trigger_status: Option<String>,
    #[serde(default)]
    pub auto_clip_status: Option<String>,
    #[serde(default)]
    pub auto_clip_diag: Option<String>,
    #[serde(default)]
    pub encoder_fps: Option<EncoderFpsStatus>,
    #[serde(default)]
    pub mic_ptt_active: bool,
    #[serde(default)]
    pub capture_monitor_hz: u32,
    #[serde(default)]
    pub cloud_connected: bool,
    #[serde(default)]
    pub cloud_uploading_clip: Option<i64>,
    #[serde(default)]
    pub cloud_upload_percent: u8,
    #[serde(default)]
    pub cloud_last_error: Option<String>,
    #[serde(default)]
    pub all_clips_missing_count: usize,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", content = "payload")]
pub enum IpcRequest {
    GetSnapshot,
    SetReplay(bool),
    SetMicEnabled(bool),
    SetAutoClipEnabled(bool),
    SetCaptureSource(Option<String>),
    SetPlaybackPause(bool),
    SaveClipNow,
    ToggleRecording,
    UpdateConfig(AppConfig),
    ToggleFavorite { id: i64 },
    RenameClip { id: i64, title: String },
    SetCollection { id: i64, collection: Option<String> },
    SetClipMarkers { id: i64, markers: Vec<ClipMarker> },
    DeleteClip { id: i64 },
    UndoDelete { id: i64 },
    TrimClip {
        id: i64,
        start_secs: f32,
        end_secs: f32,
        vertical_9_16: bool,
        #[serde(default)]
        overwrite: bool,
        #[serde(default)]
        muted_audio_tracks: Vec<usize>,
        #[serde(default)]
        cut_ranges: Vec<(f32, f32)>,
        #[serde(default)]
        audio_mute_ranges: Vec<(usize, f32, f32)>,
        #[serde(default)]
        track_volumes: Vec<(usize, f32)>,
        #[serde(default)]
        speed: f32,
    },
    PickFolder,
    SyncLibrary,
    PruneMissingClips,
    ScanExternalClips,
    ReprobeEncoder,
    ImportExternalClips { folders: Vec<String>, move_files: bool },
    LaunchSnip,
    TestOverlayToast,
    GetProblemReport,
    RetryEncoderFps,
    KeepEncoderFps,
    UploadClip { id: i64 },
    RemoveCloudCopy { id: i64, last_copy: bool },
    CloudConnect,
    CloudDisconnect,
    CloudSetGoogleSecret { secret: String },
    ShutdownDaemon,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcResponse {
    pub ok: bool,
    pub message: Option<String>,
    pub picked_folder: Option<String>,
    pub snapshot: Option<DaemonSnapshot>,
    #[serde(default)]
    pub restarting: bool,
    #[serde(default)]
    pub external_sources: Option<Vec<ExternalClipSource>>,
    #[serde(default)]
    pub problem_report: Option<String>,
}

impl IpcResponse {
    pub fn ok_snapshot(snapshot: DaemonSnapshot, message: Option<String>) -> Self {
        Self {
            ok: true,
            message,
            picked_folder: None,
            snapshot: Some(snapshot),
            restarting: false,
            external_sources: None,
            problem_report: None,
        }
    }

    pub fn ok_problem_report(report: String) -> Self {
        Self {
            ok: true,
            problem_report: Some(report),
            message: None,
            ..Self::err("")
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: Some(msg.into()),
            picked_folder: None,
            snapshot: None,
            restarting: false,
            external_sources: None,
            problem_report: None,
        }
    }
}

pub fn send_request(req: &IpcRequest) -> Result<IpcResponse, String> {
    send_request_with_timeout(req, 3000)
}

pub fn send_request_with_timeout(req: &IpcRequest, timeout_ms: u32) -> Result<IpcResponse, String> {
    send_request_on_pipe_with_timeout(PIPE_NAME, req, timeout_ms)
}

pub fn send_request_on_pipe(pipe_name: &str, req: &IpcRequest) -> Result<IpcResponse, String> {
    send_request_on_pipe_with_timeout(pipe_name, req, 3000)
}

fn send_request_on_pipe_with_timeout(
    pipe_name: &str,
    req: &IpcRequest,
    timeout_ms: u32,
) -> Result<IpcResponse, String> {
    let mut payload = serde_json::to_string(req).map_err(|e| e.to_string())?;
    payload.push('\n');
    let wide = to_wide_null(pipe_name);

    let mut handle = INVALID_HANDLE_VALUE;
    for attempt in 0..3 {
        let h = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            )
        };
        if let Ok(opened) = h {
            if opened != INVALID_HANDLE_VALUE {
                handle = opened;
                break;
            }
        }
        unsafe {
            let _ = WaitNamedPipeW(PCWSTR(wide.as_ptr()), 100);
        }
        if attempt < 2 {
            thread::sleep(Duration::from_millis(20));
        }
    }

    if handle == INVALID_HANDLE_VALUE {
        return Err("Daemon named pipe is not reachable".to_owned());
    }

    let res = (|| {
        if !write_pipe_all(handle, payload.as_bytes()) {
            return Err("write ipc request failed".to_owned());
        }
        let mut reader = PipeLineReader::new(handle);
        let line = reader
            .next_line(timeout_ms)
            .ok_or_else(|| "read ipc response timed out".to_owned())?;
        serde_json::from_str::<IpcResponse>(line.trim())
            .map_err(|e| format!("parse ipc response: {e}"))
    })();

    unsafe {
        let _ = CloseHandle(handle);
    }
    res
}

pub fn try_get_snapshot_once() -> (bool, Option<DaemonSnapshot>) {
    match send_request_on_pipe_with_timeout(PIPE_NAME, &IpcRequest::GetSnapshot, 1000) {
        Ok(resp) => (resp.ok, resp.snapshot),
        Err(_) => (false, None),
    }
}

pub fn daemon_is_running() -> bool {
    let mutex_name = to_wide_null("Local\\RewindCaptureDaemonSingleton");
    unsafe {
        match OpenMutexW(
            SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000),
            false,
            PCWSTR(mutex_name.as_ptr()),
        ) {
            Ok(h) => {
                let _ = CloseHandle(h);
                true
            }
            Err(e) => e.code() == ERROR_ACCESS_DENIED.to_hresult(),
        }
    }
}

pub fn ensure_daemon_running_with_snapshot() -> (bool, Option<DaemonSnapshot>) {
    let sibling_daemon = std::env::current_exe()
        .ok()
        .map(|p| p.with_file_name("rewind-daemon.exe"))
        .filter(|p| p.exists());

    if let Ok(resp) = send_request(&IpcRequest::GetSnapshot) {
        let version_ok = resp
            .snapshot
            .as_ref()
            .is_some_and(|s| s.daemon_version == env!("CARGO_PKG_VERSION"));
        let busy = resp.snapshot.as_ref().is_some_and(|s| {
            s.recording_active || (s.config.replay_on && s.ring_buffer_bytes > 0)
        });
        if version_ok || sibling_daemon.is_none() || busy {
            return (true, resp.snapshot);
        }
        let _ = send_request(&IpcRequest::ShutdownDaemon);
        for _ in 0..20 {
            thread::sleep(Duration::from_millis(75));
            if send_request(&IpcRequest::GetSnapshot).is_err() {
                break;
            }
        }
    }

    if daemon_is_running() {
        if foreign_daemon().is_some() {
            return (false, None);
        }
    } else if let Some(daemon_exe) = &sibling_daemon {
        let _ = crate::win_ffi::spawn_rewind_program(daemon_exe);
    }

    for _ in 0..150 {
        thread::sleep(Duration::from_millis(100));
        if let Ok(resp) = send_request(&IpcRequest::GetSnapshot) {
            return (true, resp.snapshot);
        }
    }
    (false, None)
}

struct PipeSecurity {
    sd: PSECURITY_DESCRIPTOR,
}

impl PipeSecurity {
    fn current_user_and_system() -> Option<Self> {
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
            let mut needed = 0_u32;
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
            if needed == 0 {
                let _ = CloseHandle(token);
                return None;
            }
            let mut buf = vec![0_u8; needed as usize];
            let ok = GetTokenInformation(
                token,
                TokenUser,
                Some(buf.as_mut_ptr().cast()),
                needed,
                &mut needed,
            )
            .is_ok();
            let _ = CloseHandle(token);
            if !ok {
                return None;
            }
            let user = &*(buf.as_ptr().cast::<TOKEN_USER>());
            let mut sid_w = PWSTR::null();
            if ConvertSidToStringSidW(user.User.Sid, &mut sid_w).is_err() || sid_w.is_null() {
                return None;
            }
            let sid_str = sid_w.to_string().ok();
            let _ = LocalFree(HLOCAL(sid_w.0.cast()));
            let sid_str = sid_str?;
            // The pipe is kept at Medium integrity (no-write-up) so the
            // medium-integrity UI can talk to the normal-level daemon while
            // lower-integrity processes still cannot write to it.
            let sddl = to_wide_null(&format!(
                "D:(A;;GA;;;SY)(A;;GA;;;{sid_str})S:(ML;;NW;;;ME)"
            ));
            let mut sd = PSECURITY_DESCRIPTOR::default();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .is_err()
            {
                return None;
            }
            Some(Self { sd })
        }
    }

    fn as_attributes(&mut self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.sd.0,
            bInheritHandle: false.into(),
        }
    }
}

impl Drop for PipeSecurity {
    fn drop(&mut self) {
        if !self.sd.0.is_null() {
            unsafe {
                let _ = LocalFree(HLOCAL(self.sd.0));
            }
        }
    }
}

fn process_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let proc_h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0_u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            proc_h,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(proc_h);
        (ok && len > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
    }
}

fn is_in_folder_of(path: &Path, exe: &Path) -> bool {
    let canonical = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    exe.parent()
        .is_some_and(|dir| canonical(path).parent() == Some(canonical(dir).as_path()))
}

fn daemon_from_another_folder(
    running: impl IntoIterator<Item = PathBuf>,
    my_exe: &Path,
) -> Option<PathBuf> {
    running.into_iter().find(|path| !is_in_folder_of(path, my_exe))
}

pub fn foreign_daemon() -> Option<PathBuf> {
    let my_exe = std::env::current_exe().ok()?;
    let mut running = Vec::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = Process32FirstW(snapshot, &mut entry).is_ok();
        while found {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            if String::from_utf16_lossy(&entry.szExeFile[..len]).eq_ignore_ascii_case("rewind-daemon.exe") {
                running.extend(process_path(entry.th32ProcessID));
            }
            found = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    daemon_from_another_folder(running, &my_exe)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    None,
    ShutdownOnly,
    Full,
}

impl Access {
    fn allows(self, request: &IpcRequest) -> bool {
        match self {
            Self::None => false,
            Self::ShutdownOnly => matches!(request, IpcRequest::ShutdownDaemon),
            Self::Full => true,
        }
    }
}

fn pipe_client_access(handle: HANDLE) -> Access {
    let mut pid = 0_u32;
    unsafe {
        if GetNamedPipeClientProcessId(handle, &mut pid).is_err() || pid == 0 {
            return Access::None;
        }
        let Some(client_path) = process_path(pid) else {
            return Access::None;
        };
        let name = client_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let same_dir = std::env::current_exe().is_ok_and(|me| is_in_folder_of(&client_path, &me));
        access_of(&name, same_dir)
    }
}

fn access_of(name: &str, same_dir: bool) -> Access {
    if same_dir && matches!(name, "rewind.exe" | "rewind-daemon.exe") {
        Access::Full
    } else if (name.starts_with("rewind-setup") && name.ends_with(".exe"))
        || (same_dir && name == "rewind-uninstall.exe")
    {
        Access::ShutdownOnly
    } else {
        Access::None
    }
}

fn answer_client(access: Access, line: &str, handler: &dyn Fn(IpcRequest) -> IpcResponse) -> IpcResponse {
    if line.trim().is_empty() {
        return IpcResponse::err("Empty IPC request");
    }
    match serde_json::from_str::<IpcRequest>(line.trim()) {
        Ok(request) if access.allows(&request) => handler(request),
        Ok(_) => IpcResponse::err("This program may only close Rewind"),
        Err(e) => IpcResponse::err(format!("Invalid IPC JSON: {e}")),
    }
}

pub fn run_pipe_server<F>(pipe_name: &str, stop_flag: &std::sync::atomic::AtomicBool, handler: F)
where
    F: Fn(IpcRequest) -> IpcResponse + Send + Sync,
{
    let wide = to_wide_null(pipe_name);
    let ev = unsafe { CreateEventW(None, false, false, None).ok() };
    let Some(mut pipe_sec) = PipeSecurity::current_user_and_system() else {
        return;
    };
    let mut first_instance = true;
    std::thread::scope(|scope| {
        while !stop_flag.load(std::sync::atomic::Ordering::Acquire) {
            let mut sa = pipe_sec.as_attributes();
            let open_mode = PIPE_ACCESS_DUPLEX
                | FILE_FLAG_OVERLAPPED
                | if first_instance {
                    FILE_FLAG_FIRST_PIPE_INSTANCE
                } else {
                    FILE_FLAGS_AND_ATTRIBUTES(0)
                };
            let handle: HANDLE = unsafe {
                CreateNamedPipeW(
                    PCWSTR(wide.as_ptr()),
                    open_mode,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    PIPE_UNLIMITED_INSTANCES,
                    256 * 1024,
                    64 * 1024,
                    0,
                    Some(&mut sa as *const SECURITY_ATTRIBUTES),
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                thread::sleep(Duration::from_millis(50));
                continue;
            }
            first_instance = false;

            let mut connected = false;
            let Some(ev_h) = ev else {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                break;
            };
            unsafe {
                let mut ov = OVERLAPPED {
                    hEvent: ev_h,
                    ..Default::default()
                };
                match ConnectNamedPipe(handle, Some(&mut ov)) {
                    Ok(()) => connected = true,
                    Err(_) => {
                        let err = GetLastError();
                        if err == ERROR_PIPE_CONNECTED {
                            connected = true;
                        } else if err == ERROR_IO_PENDING {
                            loop {
                                if WaitForSingleObject(ev_h, 100) == WAIT_OBJECT_0 {
                                    let mut unused = 0_u32;
                                    connected =
                                        GetOverlappedResult(handle, &ov, &mut unused, false)
                                            .is_ok();
                                    break;
                                }
                                if stop_flag.load(std::sync::atomic::Ordering::Acquire) {
                                    let _ = CancelIoEx(handle, Some(&ov));
                                    let mut unused = 0_u32;
                                    let _ = GetOverlappedResult(handle, &ov, &mut unused, true);
                                    break;
                                }
                            }
                        }
                    }
                }
            }

            const MAX_PIPE_CLIENTS: usize = 8;
            static ACTIVE_PIPE_CLIENTS: std::sync::atomic::AtomicUsize =
                std::sync::atomic::AtomicUsize::new(0);
            struct PipeClientGuard;
            impl Drop for PipeClientGuard {
                fn drop(&mut self) {
                    ACTIVE_PIPE_CLIENTS.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
                }
            }
            if connected
                && !stop_flag.load(std::sync::atomic::Ordering::Acquire)
                && ACTIVE_PIPE_CLIENTS.load(std::sync::atomic::Ordering::Acquire) < MAX_PIPE_CLIENTS
            {
                ACTIVE_PIPE_CLIENTS.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                let h_raw = handle.0 as isize;
                let h_ref = &handler;
                scope.spawn(move || {
                    let _client_guard = PipeClientGuard;
                    let h = HANDLE(h_raw as *mut std::ffi::c_void);
                    let access = pipe_client_access(h);
                    if access != Access::None {
                        let mut reader = PipeLineReader::new(h);
                        while let Some(line) = reader.next_line(5000) {
                            let resp = answer_client(access, &line, h_ref);
                            if let Ok(mut json) = serde_json::to_string(&resp) {
                                json.push('\n');
                                if !write_pipe_all(h, json.as_bytes()) {
                                    break;
                                }
                            }
                        }
                        drop(reader);
                    }
                    unsafe {
                        let _ = FlushFileBuffers(h);
                        let _ = DisconnectNamedPipe(h);
                        let _ = CloseHandle(h);
                    }
                });
            } else {
                unsafe {
                    let _ = DisconnectNamedPipe(handle);
                    let _ = CloseHandle(handle);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    });
    if let Some(ev_h) = ev {
        unsafe {
            let _ = CloseHandle(ev_h);
        }
    }
}

const MAX_PIPE_LINE_BYTES: usize = 64 * 1024 * 1024;

struct PipeLineReader {
    handle: HANDLE,
    ev: Option<HANDLE>,
    carry: Vec<u8>,
}

impl PipeLineReader {
    fn new(handle: HANDLE) -> Self {
        let ev = unsafe { CreateEventW(None, false, false, None).ok() };
        Self {
            handle,
            ev,
            carry: Vec::with_capacity(4096),
        }
    }

    fn next_line(&mut self, timeout_ms: u32) -> Option<String> {
        let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms as u64);
        loop {
            if let Some(pos) = self.carry.iter().position(|&b| b == b'\n') {
                let line = String::from_utf8_lossy(&self.carry[..pos]).into_owned();
                self.carry.drain(..=pos);
                return Some(line);
            }
            if self.carry.len() > MAX_PIPE_LINE_BYTES {
                self.carry.clear();
                return None;
            }
            let rem_ms = deadline
                .checked_duration_since(std::time::Instant::now())
                .map(|d| d.as_millis() as u32)
                .unwrap_or(0);
            if rem_ms == 0 {
                return None;
            }
            let mut buf = [0_u8; 4096];
            let read_bytes = self.read_chunk(&mut buf, rem_ms)?;
            if read_bytes == 0 {
                if self.carry.is_empty() {
                    return None;
                }
                let line = String::from_utf8_lossy(&self.carry).into_owned();
                self.carry.clear();
                return Some(line);
            }
            self.carry.extend_from_slice(&buf[..read_bytes]);
        }
    }

    fn read_chunk(&self, buf: &mut [u8], timeout_ms: u32) -> Option<usize> {
        let ev = self.ev?;
        unsafe {
            let mut ov = OVERLAPPED {
                hEvent: ev,
                ..Default::default()
            };
            let mut read_bytes = 0_u32;
            match ReadFile(self.handle, Some(buf), Some(&mut read_bytes), Some(&mut ov)) {
                Ok(()) => Some(read_bytes as usize),
                Err(_) => {
                    if GetLastError() != ERROR_IO_PENDING {
                        return None;
                    }
                    if WaitForSingleObject(ev, timeout_ms) != WAIT_OBJECT_0 {
                        let _ = CancelIoEx(self.handle, Some(&ov));
                        let mut unused = 0_u32;
                        let _ = GetOverlappedResult(self.handle, &ov, &mut unused, true);
                        return None;
                    }
                    if GetOverlappedResult(self.handle, &ov, &mut read_bytes, false).is_ok() {
                        Some(read_bytes as usize)
                    } else {
                        None
                    }
                }
            }
        }
    }
}

impl Drop for PipeLineReader {
    fn drop(&mut self) {
        if let Some(ev) = self.ev.take() {
            unsafe {
                let _ = CloseHandle(ev);
            }
        }
    }
}

fn write_pipe_all(handle: HANDLE, mut data: &[u8]) -> bool {
    let ev = unsafe { CreateEventW(None, false, false, None).ok() };
    let mut ok_all = true;
    while !data.is_empty() {
        let mut written = 0_u32;
        let ok = unsafe {
            if let Some(ev_h) = ev {
                let mut ov = OVERLAPPED {
                    hEvent: ev_h,
                    ..Default::default()
                };
                match WriteFile(handle, Some(data), Some(&mut written), Some(&mut ov)) {
                    Ok(()) => true,
                    Err(_) if GetLastError() == ERROR_IO_PENDING => {
                        if WaitForSingleObject(ev_h, 5000) == WAIT_OBJECT_0 {
                            GetOverlappedResult(handle, &ov, &mut written, false).is_ok()
                        } else {
                            let _ = CancelIoEx(handle, Some(&ov));
                            let mut unused = 0_u32;
                            let _ = GetOverlappedResult(handle, &ov, &mut unused, true);
                            false
                        }
                    }
                    Err(_) => false,
                }
            } else {
                WriteFile(handle, Some(data), Some(&mut written), None).is_ok()
            }
        };
        if !ok || written == 0 {
            ok_all = false;
            break;
        }
        data = &data[written as usize..];
    }
    if let Some(ev_h) = ev {
        unsafe {
            let _ = CloseHandle(ev_h);
        }
    }
    ok_all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_downloaded_installer_may_only_close_the_daemon() {
        for name in [
            "Rewind-Setup.exe",
            "Rewind-Setup-x64.exe",
            "Rewind-Setup-2.0.9-1234.exe",
            "Rewind-Setup-x64 (1).exe",
        ] {
            let name = name.to_ascii_lowercase();
            assert_eq!([access_of(&name, false), access_of(&name, true)], [Access::ShutdownOnly; 2], "{name}");
        }
        for (name, access) in [
            ("rewind.exe", Access::Full),
            ("rewind-daemon.exe", Access::Full),
            ("rewind-uninstall.exe", Access::ShutdownOnly),
        ] {
            assert_eq!([access_of(name, true), access_of(name, false)], [access, Access::None], "{name}");
        }
        for name in ["", "evil.exe", "my-rewind-setup.exe", "rewind-setup.exe.scr", "rewind-setup", "rewind-snip.exe"] {
            assert_eq!(access_of(name, true), Access::None, "{name}");
        }
        let handled = std::cell::Cell::new(0);
        let handler = |_: IpcRequest| {
            handled.set(handled.get() + 1);
            IpcResponse { ok: true, ..IpcResponse::err("") }
        };
        let ask = |access, request: &IpcRequest| {
            answer_client(access, &serde_json::to_string(request).unwrap(), &handler).ok
        };
        for request in [
            IpcRequest::GetSnapshot,
            IpcRequest::DeleteClip { id: 1 },
            IpcRequest::PruneMissingClips,
            IpcRequest::UploadClip { id: 1 },
            IpcRequest::RemoveCloudCopy { id: 1, last_copy: true },
            IpcRequest::CloudConnect,
            IpcRequest::CloudDisconnect,
            IpcRequest::CloudSetGoogleSecret { secret: "x".to_owned() },
            IpcRequest::UpdateConfig(AppConfig::default()),
        ] {
            assert!(!ask(Access::ShutdownOnly, &request) && !ask(Access::None, &request), "{request:?}");
            assert_eq!(handled.take(), 0, "{request:?}");
            assert!(ask(Access::Full, &request), "{request:?}");
            assert_eq!(handled.take(), 1);
        }
        assert!(ask(Access::ShutdownOnly, &IpcRequest::ShutdownDaemon));
        assert!(!ask(Access::None, &IpcRequest::ShutdownDaemon));
    }

    #[test]
    fn only_a_daemon_from_another_folder_is_reported() {
        let me = std::env::current_exe().unwrap();
        let mine = me.clone();
        let other = PathBuf::from(r"C:\Other\Rewind\rewind-daemon.exe");
        assert_eq!(daemon_from_another_folder([], &me), None);
        assert_eq!(daemon_from_another_folder([mine.clone()], &me), None);
        assert_eq!(daemon_from_another_folder([mine, other.clone()], &me), Some(other));
    }
}
