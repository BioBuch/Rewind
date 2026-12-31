use std::fs::File;
use std::path::Path;

use serde_json::{json, Value};

use super::http::{send, with_retries, Answer, Body, CHUNK};
use super::oauth::{App, Tokens};
use super::{CloudProvider, CloudUploadResult, Progress};
use crate::config::{CloudConfig, CloudProviderKind};

const BUILTIN_APP_KEY: Option<&str> = option_env!("REWIND_DROPBOX_APP_KEY");
const REDIRECT_PORT: u16 = 47_813;

pub fn has_builtin_credentials() -> bool {
    BUILTIN_APP_KEY.is_some_and(|s| !s.trim().is_empty())
}

pub fn app(cfg: &CloudConfig) -> Result<App, String> {
    let own = cfg.dropbox_app_key.trim();
    let client_id = if !own.is_empty() {
        own
    } else {
        BUILTIN_APP_KEY.map(str::trim).unwrap_or("")
    };
    if client_id.is_empty() {
        return Err("Dropbox needs a Dropbox app key in Settings".to_owned());
    }
    Ok(App {
        name: "Dropbox",
        client_id: client_id.to_owned(),
        client_secret: String::new(),
        authorize_url: "https://www.dropbox.com/oauth2/authorize".to_owned(),
        token_url: "https://api.dropboxapi.com/oauth2/token".to_owned(),
        scope: "files.content.write files.metadata.read sharing.write",
        extra: &[("token_access_type", "offline")],
        redirect_host: "localhost",
        redirect_port: REDIRECT_PORT,
    })
}

pub fn header_json(value: &Value) -> String {
    let mut units = [0_u16; 2];
    value.to_string().chars().fold(String::new(), |mut out, c| {
        if c.is_ascii() && c != '\u{7f}' {
            out.push(c);
        } else {
            for unit in c.encode_utf16(&mut units) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
        out
    })
}

pub fn failure(answer: &Answer) -> String {
    let summary = answer.json()["error_summary"].as_str().unwrap_or_default().to_owned();
    if summary.contains("insufficient_space") {
        return "Dropbox is full".to_owned();
    }
    if answer.status == 401 && !summary.starts_with("missing_scope") {
        return "The Dropbox sign-in is no longer valid. Connect again.".to_owned();
    }
    let summary: String =
        summary.chars().filter(|c| c.is_ascii_alphanumeric() || "_/".contains(*c)).take(60).collect();
    format!("Dropbox refused the request ({} {summary})", answer.status)
}

pub fn is_gone(answer: &Answer) -> bool {
    let error = &answer.json()["error"];
    answer.status == 409
        && ["path", "path_lookup"].iter().any(|at| error[at][".tag"].as_str() == Some("not_found"))
}

pub fn already_received(answer: &Answer) -> Option<u64> {
    let error = &answer.json()["error"];
    let error = if error[".tag"] == "lookup_failed" { &error["lookup_failed"] } else { error };
    (answer.status == 409 && error[".tag"] == "incorrect_offset").then(|| error["correct_offset"].as_u64())?
}

pub struct Dropbox {
    pub api: String,
    pub content: String,
    tokens: Tokens,
}

impl Dropbox {
    pub fn new(app: App, refresh_token: &str) -> Self {
        Self {
            api: "https://api.dropboxapi.com".to_owned(),
            content: "https://content.dropboxapi.com".to_owned(),
            tokens: Tokens::new(app, refresh_token),
        }
    }

    pub fn revoke(&self) {
        if let Ok(bearer) = self.tokens.bearer() {
            let _ = send("POST", &format!("{}/2/auth/token/revoke", self.api), &[bearer], Body::Bytes(&[]));
        }
    }

    fn call(&self, path: &str, body: &Value) -> Result<Answer, String> {
        let url = format!("{}{path}", self.api);
        let headers = [self.tokens.bearer()?, ("Content-Type", "application/json".to_owned())];
        let text = body.to_string();
        with_retries(&|| true, || send("POST", &url, &headers, Body::Bytes(text.as_bytes())))
    }

    fn send_part(&self, step: &str, arg: &Value, body: Body) -> Result<Answer, String> {
        let url = format!("{}/2/files/upload_session/{step}", self.content);
        let headers = [
            self.tokens.bearer()?,
            ("Content-Type", "application/octet-stream".to_owned()),
            ("Dropbox-API-Arg", header_json(arg)),
        ];
        send("POST", &url, &headers, body)
    }
}

impl CloudProvider for Dropbox {
    fn kind(&self) -> CloudProviderKind {
        CloudProviderKind::Dropbox
    }

    fn upload(&self, path: &Path, name: &str, progress: Progress) -> Result<CloudUploadResult, String> {
        let file = File::open(path).map_err(|e| format!("The clip could not be opened: {e}"))?;
        let total = file.metadata().map_err(|e| e.to_string())?.len();
        let keep_going = || progress(0);
        let started =
            with_retries(&keep_going, || self.send_part("start", &json!({ "close": false }), Body::Bytes(&[])))?;
        let json = started.json();
        let session = json["session_id"].as_str().filter(|_| started.ok()).ok_or_else(|| failure(&started))?;

        let mut from = 0;
        while from < total {
            let len = CHUNK.min(total - from);
            let arg = json!({
                "cursor": { "session_id": session, "offset": from },
                "close": from + len == total,
            });
            let sent = with_retries(&|| progress(from), || {
                self.send_part("append_v2", &arg, Body::File { file: &file, from, len, progress })
            })?;
            if !sent.ok() && already_received(&sent) != Some(from + len) {
                return Err(failure(&sent));
            }
            from += len;
        }

        let arg = json!({
            "cursor": { "session_id": session, "offset": total },
            "commit": { "path": format!("/{name}"), "mode": "add", "autorename": true, "mute": true },
        });
        let done = with_retries(&|| true, || self.send_part("finish", &arg, Body::Bytes(&[])))?;
        let json = done.json();
        let id = json["id"].as_str().filter(|_| done.ok()).ok_or_else(|| failure(&done))?.to_owned();
        let size_bytes = json["size"].as_u64().unwrap_or(0);

        let shared = self.call("/2/sharing/create_shared_link_with_settings", &json!({ "path": id }));
        let url = shared.and_then(|answer| {
            let url = answer.json()["url"].as_str().filter(|_| answer.ok()).map(str::to_owned);
            url.ok_or_else(|| failure(&answer))
        });
        match url {
            Ok(share_url) => Ok(CloudUploadResult { remote_id: id, share_url, size_bytes }),
            Err(e) => {
                let _ = self.delete(&id);
                Err(e)
            }
        }
    }

    fn verify(&self, remote_id: &str, expected_bytes: u64) -> Result<bool, String> {
        let answer = self.call("/2/files/get_metadata", &json!({ "path": remote_id }))?;
        if is_gone(&answer) {
            return Ok(false);
        }
        if !answer.ok() {
            return Err(failure(&answer));
        }
        Ok(answer.json()["size"].as_u64() == Some(expected_bytes))
    }

    fn delete(&self, remote_id: &str) -> Result<(), String> {
        let answer = self.call("/2/files/delete_v2", &json!({ "path": remote_id }))?;
        if answer.ok() || is_gone(&answer) { Ok(()) } else { Err(failure(&answer)) }
    }
}
