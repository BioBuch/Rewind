use std::ffi::c_void;
use std::fs::File;
use std::os::windows::fs::FileExt;
use std::time::{Duration, Instant};

use serde_json::Value;
use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts, WinHttpWriteData, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_DISABLE_AUTHENTICATION, WINHTTP_DISABLE_COOKIES, WINHTTP_DISABLE_REDIRECTS,
    WINHTTP_FLAG_ESCAPE_DISABLE, WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS,
    WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_RAW_HEADERS_CRLF,
    WINHTTP_QUERY_STATUS_CODE,
};

use super::Progress;
use crate::win_ffi::to_wide_null;

pub const PAUSED: &str = "The upload was paused";
const LOST: &str = "The connection to the cloud storage was interrupted";
const MAX_ANSWER_BYTES: usize = 4 * 1024 * 1024;
const WAITS_SECS: [u64; 3] = [2, 8, 20];
pub const CHUNK: u64 = if cfg!(test) { 512 * 1024 } else { 32 * 1024 * 1024 };

pub enum Body<'a> {
    Bytes(&'a [u8]),
    File { file: &'a File, from: u64, len: u64, progress: Progress<'a> },
}

pub struct Answer {
    pub status: u32,
    headers: String,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }

    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_default()
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn is_temporary(&self) -> bool {
        self.status == 429 || (500..600).contains(&self.status)
    }
}

pub struct Target {
    pub secure: bool,
    pub authority: String,
    host: String,
    port: u16,
    path: String,
}

pub fn target(url: &str) -> Result<Target, String> {
    let bad = || "This cloud storage address is not valid".to_owned();
    if !url.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(bad());
    }
    let (scheme, rest) = url.split_once("://").ok_or_else(bad)?;
    let secure = scheme.eq_ignore_ascii_case("https");
    let split = rest.find('/').unwrap_or(rest.len());
    let (authority, path) = rest.split_at(split);
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => (host, port.parse().map_err(|_| bad())?),
        None => (authority, if secure { 443 } else { 80 }),
    };
    if host.is_empty() || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b)) {
        return Err(bad());
    }
    if !secure && !(scheme.eq_ignore_ascii_case("http") && host == "127.0.0.1") {
        return Err("The cloud storage address must start with https://".to_owned());
    }
    let path = if path.is_empty() { "/" } else { path };
    let authority = authority.to_ascii_lowercase();
    Ok(Target { secure, authority, host: host.to_owned(), port, path: path.to_owned() })
}

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> Result<Self, String> {
        if raw.is_null() { Err(LOST.to_owned()) } else { Ok(Self(raw)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

pub fn send(method: &str, url: &str, headers: &[(&str, String)], body: Body) -> Result<Answer, String> {
    let to = target(url)?;
    let mut lines = String::new();
    for (name, value) in headers {
        if value.bytes().any(|b| !(0x20..0x7F).contains(&b)) {
            return Err("This cloud storage setting contains characters that are not allowed".to_owned());
        }
        lines.push_str(&format!("{name}: {value}\r\n"));
    }
    let lines: Vec<u16> = lines.encode_utf16().collect();
    let lost = |_| LOST.to_owned();
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("Rewind"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 15_000, 15_000, 30_000, 60_000).map_err(lost)?;
        let host = to_wide_null(&to.host);
        let server = Handle::new(WinHttpConnect(session.0, PCWSTR(host.as_ptr()), to.port, 0))?;
        let (verb, path) = (to_wide_null(method), to_wide_null(&to.path));
        let secure = if to.secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let request = Handle::new(WinHttpOpenRequest(
            server.0,
            PCWSTR(verb.as_ptr()),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            secure | WINHTTP_FLAG_ESCAPE_DISABLE,
        ))?;
        let off = WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        WinHttpSetOption(Some(request.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&off.to_ne_bytes()))
            .map_err(lost)?;

        let lines = (!lines.is_empty()).then_some(lines.as_slice());
        match body {
            Body::Bytes(bytes) => {
                let data = (!bytes.is_empty()).then_some(bytes.as_ptr().cast());
                let len = bytes.len() as u32;
                WinHttpSendRequest(request.0, lines, data, len, len, 0).map_err(lost)?;
            }
            Body::File { file, from, len, progress } => {
                let total = u32::try_from(len).map_err(|_| "This clip is too large to upload".to_owned())?;
                WinHttpSendRequest(request.0, lines, None, 0, total, 0).map_err(lost)?;
                let mut buffer = vec![0_u8; 256 * 1024];
                let mut sent = 0_u64;
                while sent < len {
                    if !progress(from + sent) {
                        return Err(PAUSED.to_owned());
                    }
                    let want = (len - sent).min(buffer.len() as u64) as usize;
                    let read = file
                        .seek_read(&mut buffer[..want], from + sent)
                        .ok()
                        .filter(|n| *n > 0)
                        .ok_or("The clip could not be read")?;
                    let mut done = 0;
                    while done < read {
                        let mut written = 0;
                        let next = buffer[done..read].as_ptr().cast();
                        WinHttpWriteData(request.0, Some(next), (read - done) as u32, &mut written)
                            .map_err(lost)?;
                        done += written as usize;
                    }
                    sent += read as u64;
                }
            }
        }
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(lost)?;

        let (mut status, mut size) = (0_u32, 4_u32);
        let number = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        let into = Some((&raw mut status).cast());
        WinHttpQueryHeaders(request.0, number, PCWSTR::null(), into, &mut size, std::ptr::null_mut())
            .map_err(lost)?;
        let raw = WINHTTP_QUERY_RAW_HEADERS_CRLF;
        let mut size = 0_u32;
        let _ = WinHttpQueryHeaders(request.0, raw, PCWSTR::null(), None, &mut size, std::ptr::null_mut());
        let mut text = vec![0_u16; size as usize / 2 + 1];
        let into = Some(text.as_mut_ptr().cast());
        WinHttpQueryHeaders(request.0, raw, PCWSTR::null(), into, &mut size, std::ptr::null_mut())
            .map_err(lost)?;
        text.truncate(size as usize / 2);

        let mut body = Vec::new();
        let mut buffer = vec![0_u8; 16 * 1024];
        while body.len() < MAX_ANSWER_BYTES {
            let mut read = 0;
            WinHttpReadData(request.0, buffer.as_mut_ptr().cast(), buffer.len() as u32, &mut read)
                .map_err(lost)?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&buffer[..read as usize]);
        }
        Ok(Answer { status, headers: String::from_utf16_lossy(&text), body })
    }
}

pub fn wait(secs: u64, keep_going: &dyn Fn() -> bool) -> Result<(), String> {
    let time = if cfg!(test) { Duration::from_millis(secs) } else { Duration::from_secs(secs) };
    let until = Instant::now() + time;
    while Instant::now() < until {
        if !keep_going() {
            return Err(PAUSED.to_owned());
        }
        std::thread::sleep(Duration::from_millis(100).min(time));
    }
    Ok(())
}

pub fn with_retries(
    keep_going: &dyn Fn() -> bool,
    mut attempt: impl FnMut() -> Result<Answer, String>,
) -> Result<Answer, String> {
    let mut waits = WAITS_SECS.into_iter();
    loop {
        let result = attempt();
        let again = match &result {
            Ok(answer) => answer.is_temporary(),
            Err(e) => e == LOST,
        };
        match waits.next().filter(|_| again) {
            Some(secs) => wait(secs, keep_going)?,
            None => return result,
        }
    }
}
