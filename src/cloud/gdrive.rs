use std::fs::File;
use std::path::Path;

use serde_json::{json, Value};

use super::http::{send, wait, with_retries, Answer, Body, CHUNK, PAUSED};
use super::oauth::{post_form, App, Tokens};
use super::{mime_of, uri_encode, CloudProvider, CloudUploadResult, Progress};
use crate::config::{CloudConfig, CloudProviderKind};

pub const NOT_IN_ACCOUNT: &str =
    "Google Drive cannot find this clip in the connected account, so its link was kept";
const BUILTIN_CLIENT_ID: Option<&str> = option_env!("REWIND_GDRIVE_CLIENT_ID");
const BUILTIN_CLIENT_SECRET: Option<&str> = option_env!("REWIND_GDRIVE_CLIENT_SECRET");
const API: &str = "https://www.googleapis.com";

pub fn has_builtin_credentials() -> bool {
    BUILTIN_CLIENT_ID.is_some_and(|s| !s.trim().is_empty())
}

pub fn keys<'a>(own: (&'a str, &'a str), builtin: (&'a str, &'a str)) -> (&'a str, &'a str) {
    let (id, secret) = if own.0.trim().is_empty() { builtin } else { own };
    (id.trim(), secret.trim())
}

pub fn app(cfg: &CloudConfig, client_secret: &str) -> Result<App, String> {
    let (client_id, secret) = keys(
        (&cfg.gdrive_client_id, client_secret),
        (BUILTIN_CLIENT_ID.unwrap_or(""), BUILTIN_CLIENT_SECRET.unwrap_or("")),
    );
    if client_id.is_empty() {
        return Err("Google Drive needs a Google client ID in Settings".to_owned());
    }
    Ok(App {
        name: "Google Drive",
        client_id: client_id.to_owned(),
        client_secret: secret.to_owned(),
        authorize_url: "https://accounts.google.com/o/oauth2/v2/auth".to_owned(),
        token_url: "https://oauth2.googleapis.com/token".to_owned(),
        scope: "https://www.googleapis.com/auth/drive.file",
        extra: &[("access_type", "offline"), ("prompt", "consent")],
    })
}

pub fn revoke(token: &str) {
    if !token.is_empty() {
        let _ = post_form("https://oauth2.googleapis.com/revoke", &[("token", token)]);
    }
}

pub fn share_url(id: &str) -> String {
    format!("https://drive.google.com/file/d/{id}/view")
}

pub fn received_bytes(answer: &Answer) -> u64 {
    let last = answer.header("Range").and_then(|r| r.strip_prefix("bytes=0-")?.parse::<u64>().ok());
    last.map_or(0, |last| last + 1)
}

pub fn failure(answer: &Answer) -> String {
    let json = answer.json();
    let reason = json["error"]["errors"][0]["reason"].as_str().unwrap_or_default();
    match (answer.status, reason) {
        (_, "storageQuotaExceeded") => "Google Drive is full".to_owned(),
        (401, _) => "The Google Drive sign-in is no longer valid. Connect again.".to_owned(),
        (status, reason) => {
            let reason: String = reason.chars().filter(char::is_ascii_alphanumeric).take(40).collect();
            format!("Google Drive refused the request ({status} {reason})")
        }
    }
}

pub fn matches_size(file: &Value, expected: u64) -> bool {
    let size = file["size"].as_str().and_then(|s| s.parse::<u64>().ok());
    size == Some(expected) && !file["trashed"].as_bool().unwrap_or(false)
}

pub struct GoogleDrive {
    pub api: String,
    tokens: Tokens,
}

impl GoogleDrive {
    pub fn new(app: App, refresh_token: &str) -> Self {
        Self { api: API.to_owned(), tokens: Tokens::new(app, refresh_token) }
    }

    fn call(&self, method: &str, path: &str, body: Option<Value>, keep_going: &dyn Fn() -> bool) -> Result<Answer, String> {
        let url = format!("{}{path}", self.api);
        let text = body.map(|b| b.to_string()).unwrap_or_default();
        let headers = [self.tokens.bearer()?, ("Content-Type", "application/json; charset=UTF-8".to_owned())];
        with_retries(keep_going, || send(method, &url, &headers, Body::Bytes(text.as_bytes())))
    }

    fn send_file(&self, session: &str, file: &File, total: u64, progress: Progress) -> Result<String, String> {
        let (mut from, mut failures) = (0_u64, 0_u64);
        let mut ask = false;
        loop {
            let sent = if ask {
                let range = [("Content-Range", format!("bytes */{total}"))];
                send("PUT", session, &range, Body::Bytes(&[]))
            } else {
                let len = CHUNK.min(total - from);
                let range = [("Content-Range", format!("bytes {from}-{}/{total}", from + len - 1))];
                send("PUT", session, &range, Body::File { file, from, len, progress })
            };
            match sent {
                Ok(done) if done.ok() => {
                    let id = done.json()["id"].as_str().map(str::to_owned);
                    return id.ok_or_else(|| "Google Drive did not name the uploaded clip".to_owned());
                }
                Ok(more) if more.status == 308 => {
                    let received = received_bytes(&more);
                    if received >= total {
                        return Err("Google Drive did not finish the upload".to_owned());
                    }
                    failures = if received > from { 0 } else { failures + 1 };
                    from = received;
                    ask = false;
                }
                Ok(bad) if bad.status != 429 && bad.status < 500 => return Err(failure(&bad)),
                Err(e) if e == PAUSED => return Err(e),
                _ => {
                    failures += 1;
                    ask = true;
                }
            }
            if failures > 5 {
                return Err("The connection to Google Drive was interrupted".to_owned());
            }
            if failures > 0 {
                wait(failures * 3, &|| progress(from))?;
            }
        }
    }
}

impl CloudProvider for GoogleDrive {
    fn kind(&self) -> CloudProviderKind {
        CloudProviderKind::GoogleDrive
    }

    fn upload(&self, path: &Path, name: &str, progress: Progress) -> Result<CloudUploadResult, String> {
        let file = File::open(path).map_err(|e| format!("The clip could not be opened: {e}"))?;
        let total = file.metadata().map_err(|e| e.to_string())?.len();
        let about = json!({ "name": name, "mimeType": mime_of(name) }).to_string();
        let headers = [
            self.tokens.bearer()?,
            ("Content-Type", "application/json; charset=UTF-8".to_owned()),
            ("X-Upload-Content-Type", mime_of(name).to_owned()),
            ("X-Upload-Content-Length", total.to_string()),
        ];
        let url = format!("{}/upload/drive/v3/files?uploadType=resumable&fields=id", self.api);
        let keep_going = || progress(0);
        let started = with_retries(&keep_going, || send("POST", &url, &headers, Body::Bytes(about.as_bytes())))?;
        let session = started.header("Location").filter(|_| started.ok()).ok_or_else(|| failure(&started))?;
        let id = self.send_file(session, &file, total, progress)?;

        let everyone = json!({ "role": "reader", "type": "anyone" });
        let path = format!("/drive/v3/files/{}/permissions", uri_encode(&id));
        let shared = self.call("POST", &path, Some(everyone), &|| true);
        match shared {
            Ok(answer) if answer.ok() => {}
            other => {
                let _ = self.delete(&id);
                return Err(other.map_or_else(|e| e, |answer| failure(&answer)));
            }
        }
        Ok(CloudUploadResult { share_url: share_url(&id), remote_id: id, size_bytes: total })
    }

    fn verify(&self, remote_id: &str, expected_bytes: u64) -> Result<bool, String> {
        let path = format!("/drive/v3/files/{}?fields=size,trashed", uri_encode(remote_id));
        let answer = self.call("GET", &path, None, &|| true)?;
        match answer.status {
            200 => Ok(matches_size(&answer.json(), expected_bytes)),
            404 => Ok(false),
            _ => Err(failure(&answer)),
        }
    }

    fn delete(&self, remote_id: &str) -> Result<(), String> {
        let path = format!("/drive/v3/files/{}", uri_encode(remote_id));
        let answer = self.call("DELETE", &path, None, &|| true)?;
        match answer.status {
            404 => Err(NOT_IN_ACCOUNT.to_owned()),
            _ if answer.ok() => Ok(()),
            _ => Err(failure(&answer)),
        }
    }
}
