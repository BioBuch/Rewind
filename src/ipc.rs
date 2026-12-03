use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::Command;
use std::thread;
use std::time::Duration;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL,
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
    CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, WaitNamedPipeW, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, OpenMutexW, OpenProcessToken, WaitForSingleObject,
    SYNCHRONIZATION_ACCESS_RIGHTS,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

use crate::capture::HardwareInfo;
use crate::config::AppConfig;
use crate::library::{ClipRecord, ExternalClipSource};
use crate::win_ffi::to_wide_null;

pub const PIPE_NAME: &str = r"\\.\pipe\RewindCaptureDaemonPipe";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonEvent {
    pub message: String,
    pub unix_secs: i64,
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
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", content = "payload")]
pub enum IpcRequest {
    GetSnapshot,
    SetReplay(bool),
    SetCaptureSource(Option<String>),
    SaveClipNow,
    ToggleRecording,
    UpdateConfig(AppConfig),
    ToggleFavorite { id: i64 },
    RenameClip { id: i64, title: String },
    SetCollection { id: i64, collection: Option<String> },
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
    },
    PickFolder,
    SyncLibrary,
    ScanExternalClips,
    ReprobeEncoder,
    ImportExternalClips { folders: Vec<String>, move_files: bool },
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
    for attempt in 0..8 {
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
            let _ = WaitNamedPipeW(PCWSTR(wide.as_ptr()), 150);
        }
        if attempt < 7 {
            thread::sleep(Duration::from_millis(30));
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
    let Ok(mut pipe) = OpenOptions::new().read(true).write(true).open(PIPE_NAME) else {
        return (false, None);
    };
    let Ok(payload) = serde_json::to_string(&IpcRequest::GetSnapshot) else {
        return (false, None);
    };
    if pipe.write_all(payload.as_bytes()).is_err()
        || pipe.write_all(b"\n").is_err()
        || pipe.flush().is_err()
    {
        return (false, None);
    }
    const MAX_IPC_LINE: u64 = 2 * 1024 * 1024;
    let mut reader = BufReader::new(pipe).take(MAX_IPC_LINE);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return (false, None);
    }
    if line.len() as u64 >= MAX_IPC_LINE && !line.ends_with('\n') {
        return (false, None);
    }
    match serde_json::from_str::<IpcResponse>(line.trim()) {
        Ok(resp) => (true, resp.snapshot),
        Err(_) => (false, None),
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

    let mutex_name = to_wide_null("Local\\RewindCaptureDaemonSingleton");
    let already_running = unsafe {
        match OpenMutexW(
            SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000),
            false,
            PCWSTR(mutex_name.as_ptr()),
        ) {
            Ok(h) => {
                let _ = CloseHandle(h);
                true
            }
            Err(_) => false,
        }
    };

    if !already_running {
        if let Some(daemon_exe) = &sibling_daemon {
            let _ = Command::new(daemon_exe).spawn();
        }
    }

    for _ in 0..25 {
        thread::sleep(Duration::from_millis(80));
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
            let sddl = to_wide_null(&format!("D:(A;;GA;;;SY)(A;;GA;;;{sid_str})"));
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

pub fn run_pipe_server<F>(pipe_name: &str, stop_flag: &std::sync::atomic::AtomicBool, handler: F)
where
    F: Fn(IpcRequest) -> IpcResponse + Send + Sync,
{
    let wide = to_wide_null(pipe_name);
    let ev = unsafe { CreateEventW(None, true, false, None).ok() };
    let mut pipe_sec = PipeSecurity::current_user_and_system();
    std::thread::scope(|scope| {
        while !stop_flag.load(std::sync::atomic::Ordering::Acquire) {
            let mut sa = pipe_sec.as_mut().map(PipeSecurity::as_attributes);
            let sa_ptr = sa.as_mut().map(|s| s as *const SECURITY_ATTRIBUTES);
            let handle: HANDLE = unsafe {
                CreateNamedPipeW(
                    PCWSTR(wide.as_ptr()),
                    PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    PIPE_UNLIMITED_INSTANCES,
                    256 * 1024,
                    64 * 1024,
                    0,
                    sa_ptr,
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                thread::sleep(Duration::from_millis(50));
                continue;
            }

            let mut connected = false;
            if let Some(ev_h) = ev {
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
                                while !stop_flag.load(std::sync::atomic::Ordering::Acquire) {
                                    if WaitForSingleObject(ev_h, 100) == WAIT_OBJECT_0 {
                                        let mut unused = 0_u32;
                                        connected =
                                            GetOverlappedResult(handle, &ov, &mut unused, false)
                                                .is_ok();
                                        break;
                                    }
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
                    let mut reader = PipeLineReader::new(h);
                    while let Some(line) = reader.next_line(5000) {
                        let resp = if line.trim().is_empty() {
                            IpcResponse::err("Empty IPC request")
                        } else {
                            match serde_json::from_str::<IpcRequest>(line.trim()) {
                                Ok(req) => h_ref(req),
                                Err(e) => IpcResponse::err(format!("Invalid IPC JSON: {e}")),
                            }
                        };
                        if let Ok(mut json) = serde_json::to_string(&resp) {
                            json.push('\n');
                            if !write_pipe_all(h, json.as_bytes()) {
                                break;
                            }
                        }
                    }
                    drop(reader);
                    unsafe {
                        let _ = FlushFileBuffers(h);
                        let _ = DisconnectNamedPipe(h);
                        let _ = CloseHandle(h);
                    }
                });
            } else {
                unsafe {
                    let _ = CloseHandle(handle);
                }
            }
        }
    });
    if let Some(ev_h) = ev {
        unsafe {
            let _ = CloseHandle(ev_h);
        }
    }
}

struct PipeLineReader {
    handle: HANDLE,
    ev: Option<HANDLE>,
    carry: Vec<u8>,
}

impl PipeLineReader {
    fn new(handle: HANDLE) -> Self {
        let ev = unsafe { CreateEventW(None, true, false, None).ok() };
        Self {
            handle,
            ev,
            carry: Vec::with_capacity(4096),
        }
    }

    fn next_line(&mut self, timeout_ms: u32) -> Option<String> {
        loop {
            if let Some(pos) = self.carry.iter().position(|&b| b == b'\n') {
                let line = String::from_utf8_lossy(&self.carry[..pos]).into_owned();
                self.carry.drain(..=pos);
                return Some(line);
            }
            if self.carry.len() > 2 * 1024 * 1024 {
                self.carry.clear();
                return None;
            }
            let mut buf = [0_u8; 4096];
            let read_bytes = self.read_chunk(&mut buf, timeout_ms)?;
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
    let ev = unsafe { CreateEventW(None, true, false, None).ok() };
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
                        WaitForSingleObject(ev_h, 5000) == WAIT_OBJECT_0
                            && GetOverlappedResult(handle, &ov, &mut written, false).is_ok()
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
