use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use super::http::{send, with_retries, Answer, Body};
use super::{random_bytes, sha256, uri_encode};
use crate::share_code::base64url_encode;
use crate::win_ffi::to_wide_null;

const SIGN_IN_TIME: Duration = Duration::from_secs(300);
const PAGE: &str = "<!doctype html><meta charset=utf-8><title>Rewind</title>\
<body style=\"font:18px Segoe UI,sans-serif;margin:15vh auto;max-width:30em;text-align:center\">";

#[derive(Clone)]
pub struct App {
    pub name: &'static str,
    pub client_id: String,
    pub client_secret: String,
    pub authorize_url: String,
    pub token_url: String,
    pub scope: &'static str,
    pub extra: &'static [(&'static str, &'static str)],
    pub redirect_host: &'static str,
    pub redirect_port: u16,
}

pub fn form(fields: &[(&str, &str)]) -> String {
    let pairs: Vec<String> = fields.iter().map(|(k, v)| format!("{k}={}", uri_encode(v, ""))).collect();
    pairs.join("&")
}

pub fn post_form(url: &str, fields: &[(&str, &str)]) -> Result<Answer, String> {
    let kind = [("Content-Type", "application/x-www-form-urlencoded".to_owned())];
    send("POST", url, &kind, Body::Bytes(form(fields).as_bytes()))
}

pub fn challenge_of(verifier: &str) -> String {
    base64url_encode(&sha256(verifier.as_bytes()))
}

pub fn open_in_browser(url: &str) -> Result<(), String> {
    let url = to_wide_null(url);
    let result = unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(url.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL)
    };
    if result.0 as usize > 32 { Ok(()) } else { Err("The web browser could not be opened".to_owned()) }
}

fn percent_decode(text: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        out.push(match b {
            b'%' => {
                let pair = [bytes.next()?, bytes.next()?];
                u8::from_str_radix(std::str::from_utf8(&pair).ok()?, 16).ok()?
            }
            b'+' => b' ',
            _ => b,
        });
    }
    String::from_utf8(out).ok()
}

pub fn read_callback(request: &str, state: &str) -> Option<Result<String, String>> {
    let target = request.strip_prefix("GET /")?.split_whitespace().next()?;
    let (_, query) = target.split_once('?')?;
    let field = |name: &str| {
        query.split('&').find_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            (key == name).then(|| percent_decode(value))?
        })
    };
    if field("state")? != state {
        return None;
    }
    match field("code").filter(|c| !c.is_empty()) {
        Some(code) => Some(Ok(code)),
        None => Some(Err("The sign-in was cancelled".to_owned())),
    }
}

fn answer(mut stream: TcpStream, state: &str) -> Option<Result<String, String>> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let (mut request, mut buffer) = (Vec::new(), [0_u8; 4096]);
    while request.len() < 16 * 1024 && !request.windows(4).any(|end| end == b"\r\n\r\n") {
        match stream.read(&mut buffer) {
            Ok(n) if n > 0 => request.extend_from_slice(&buffer[..n]),
            _ => break,
        }
    }
    let result = read_callback(&String::from_utf8_lossy(&request), state);
    let (status, text) = match &result {
        Some(Ok(_)) => ("200 OK", "You are signed in. Close this tab and go back to Rewind."),
        Some(Err(_)) => ("200 OK", "The sign-in was cancelled. Close this tab and go back to Rewind."),
        None => ("404 Not Found", "Nothing here."),
    };
    let page = format!("{PAGE}{text}");
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Referrer-Policy: no-referrer\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
    result
}

pub fn sign_in(
    app: &App,
    keep_going: &dyn Fn() -> bool,
    open: &dyn Fn(&str) -> Result<(), String>,
) -> Result<String, String> {
    static LATEST: AtomicU64 = AtomicU64::new(0);
    let mine = LATEST.fetch_add(1, Ordering::AcqRel) + 1;
    let started = Instant::now();
    let listener = loop {
        match TcpListener::bind(("127.0.0.1", app.redirect_port)) {
            Ok(listener) => break listener,
            Err(_) if started.elapsed() < Duration::from_secs(4) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(format!("The sign-in could not start: {e}")),
        }
    };
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;

    let redirect = format!("http://{}:{port}/", app.redirect_host);
    let verifier = base64url_encode(&random_bytes::<48>());
    let state = base64url_encode(&random_bytes::<24>());
    let challenge = challenge_of(&verifier);
    let mut fields = vec![
        ("client_id", app.client_id.as_str()),
        ("redirect_uri", &redirect),
        ("response_type", "code"),
        ("scope", app.scope),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("state", &state),
    ];
    fields.extend(app.extra);
    open(&format!("{}?{}", app.authorize_url, form(&fields)))?;

    let code = loop {
        if !keep_going() || LATEST.load(Ordering::Acquire) != mine {
            return Err("The sign-in was cancelled".to_owned());
        }
        if started.elapsed() > SIGN_IN_TIME {
            return Err("The sign-in took too long. Try again.".to_owned());
        }
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some(result) = answer(stream, &state) {
                    break result?;
                }
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    drop(listener);

    let mut fields = vec![
        ("client_id", app.client_id.as_str()),
        ("code", &code),
        ("code_verifier", &verifier),
        ("grant_type", "authorization_code"),
        ("redirect_uri", &redirect),
    ];
    if !app.client_secret.is_empty() {
        fields.push(("client_secret", &app.client_secret));
    }
    let answer = post_form(&app.token_url, &fields)?;
    let token = answer.json()["refresh_token"].as_str().map(str::to_owned);
    token.filter(|t| answer.ok() && !t.is_empty()).ok_or_else(|| refused(app, &answer))
}

fn refused(app: &App, answer: &Answer) -> String {
    let json = answer.json();
    let reason: String = json["error"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(40)
        .collect();
    if reason == "invalid_grant" {
        return format!("The {} sign-in is no longer valid. Connect again.", app.name);
    }
    format!("{} refused the sign-in ({} {reason})", app.name, answer.status)
}

pub struct Tokens {
    app: App,
    refresh: String,
    access: Mutex<Option<(String, Instant)>>,
}

impl Tokens {
    pub fn new(app: App, refresh: &str) -> Self {
        Self { app, refresh: refresh.to_owned(), access: Mutex::new(None) }
    }

    pub fn bearer(&self) -> Result<(&'static str, String), String> {
        let mut access = self.access.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((token, until)) = access.as_ref() {
            if Instant::now() < *until {
                return Ok(("Authorization", format!("Bearer {token}")));
            }
        }
        let mut fields = vec![
            ("client_id", self.app.client_id.as_str()),
            ("grant_type", "refresh_token"),
            ("refresh_token", &self.refresh),
        ];
        if !self.app.client_secret.is_empty() {
            fields.push(("client_secret", &self.app.client_secret));
        }
        let answer = with_retries(&|| true, || post_form(&self.app.token_url, &fields))?;
        let json = answer.json();
        let token = json["access_token"].as_str().filter(|t| answer.ok() && !t.is_empty());
        let token = token.ok_or_else(|| refused(&self.app, &answer))?.to_owned();
        let secs = json["expires_in"].as_u64().unwrap_or(3600).saturating_sub(600);
        let header = format!("Bearer {token}");
        *access = Some((token, Instant::now() + Duration::from_secs(secs)));
        Ok(("Authorization", header))
    }
}
