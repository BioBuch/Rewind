use std::fs::{File, OpenOptions};
use std::io::{Read, Write};

use serde_json::{json, Value};

pub struct DiscordRpcClient {
    pipe: Option<File>,
    connected_client_id: String,
    req_seq: u64,
}

impl DiscordRpcClient {
    pub fn new() -> Self {
        Self {
            pipe: None,
            connected_client_id: String::new(),
            req_seq: 0,
        }
    }

    pub fn is_connected_to(&self, client_id: &str) -> bool {
        self.pipe.is_some() && self.connected_client_id == client_id
    }

    pub fn disconnect(&mut self) {
        self.pipe = None;
        self.connected_client_id.clear();
    }

    pub fn ensure_connected(&mut self, client_id: &str) -> bool {
        let trimmed = client_id.trim();
        if trimmed.is_empty() {
            self.disconnect();
            return false;
        }
        if self.is_connected_to(trimmed) {
            return true;
        }
        self.disconnect();
        for idx in 0..10 {
            let path = format!(r"\\.\pipe\discord-ipc-{idx}");
            if let Ok(mut f) = OpenOptions::new().read(true).write(true).open(&path) {
                let handshake = json!({ "v": 1, "client_id": trimmed }).to_string();
                if write_frame(&mut f, 0, handshake.as_bytes()).is_ok()
                    && matches!(read_frame(&mut f), Some((1, _)))
                {
                    self.pipe = Some(f);
                    self.connected_client_id = trimmed.to_owned();
                    return true;
                }
            }
        }
        false
    }

    pub fn set_activity(
        &mut self,
        client_id: &str,
        name: &str,
        details: &str,
        state: &str,
        start_unix: i64,
        art: Option<(&str, &str, &str)>,
    ) -> bool {
        if !self.ensure_connected(client_id) {
            return false;
        }
        self.req_seq = self.req_seq.wrapping_add(1);
        let payload = build_set_activity_json(
            std::process::id(),
            self.req_seq,
            name,
            details,
            state,
            start_unix,
            art,
        );
        let Some(f) = self.pipe.as_mut() else {
            return false;
        };
        if write_frame(f, 1, payload.as_bytes()).is_err() {
            self.disconnect();
            return false;
        }
        match read_frame(f) {
            Some((1, val))
                if val.get("evt").and_then(|v| v.as_str()) != Some("ERROR") =>
            {
                true
            }
            Some((op, val)) => {
                crate::log::warn(
                    "discord_rpc",
                    &format!("SET_ACTIVITY rejected (op={op}): {val}"),
                );
                self.disconnect();
                false
            }
            None => {
                self.disconnect();
                false
            }
        }
    }

    pub fn clear_activity(&mut self) {
        let Some(f) = self.pipe.as_mut() else {
            return;
        };
        self.req_seq = self.req_seq.wrapping_add(1);
        let payload = json!({
            "cmd": "SET_ACTIVITY",
            "args": { "pid": std::process::id() },
            "nonce": format!("rewind-{}", self.req_seq)
        })
        .to_string();
        if write_frame(f, 1, payload.as_bytes()).is_err() {
            self.disconnect();
            return;
        }
        if read_frame(f).is_none() {
            self.disconnect();
        }
    }
}

impl Default for DiscordRpcClient {
    fn default() -> Self {
        Self::new()
    }
}

pub fn build_activity_strings(
    active_game: Option<&str>,
    replay_on: bool,
    _resolution_label: &str,
    _fps: u32,
) -> (String, String) {
    let replay_lbl = if replay_on {
        "Replay On".to_owned()
    } else {
        "Replay Paused".to_owned()
    };
    match active_game {
        Some("Desktop") => ("Idle on Desktop".to_owned(), replay_lbl),
        Some(g) => (format!("Clipping {g}"), "with Rewind".to_owned()),
        None => ("Idle · Ready to Clip".to_owned(), replay_lbl),
    }
}

pub fn build_set_activity_json(
    pid: u32,
    req_id: u64,
    name: &str,
    details: &str,
    state: &str,
    start_unix: i64,
    art: Option<(&str, &str, &str)>,
) -> String {
    let assets = match art {
        Some((url, tooltip, badge_url)) => json!({
            "large_image": url,
            "large_text": tooltip,
            "small_image": badge_url,
            "small_text": "Rewind"
        }),
        None => json!({
            "large_image": "rewind_logo",
            "large_text": "Rewind — A clipping software"
        }),
    };
    let mut activity = json!({
        "name": name,
        "details": details,
        "status_display_type": 0,
        "timestamps": { "start": start_unix },
        "assets": assets,
        "buttons": [
            {
                "label": "Download Rewind",
                "url": "https://github.com/BioBuch/Rewind/releases/latest"
            }
        ]
    });
    if !state.is_empty() {
        activity["state"] = Value::String(state.to_owned());
    }
    json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": pid,
            "activity": activity
        },
        "nonce": format!("rewind-{req_id}")
    })
    .to_string()
}

pub fn encode_ipc_frame(opcode: u32, payload: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(8 + payload.len());
    buf.extend_from_slice(&opcode.to_le_bytes());
    buf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    buf.extend_from_slice(payload);
    buf
}

fn write_frame(f: &mut File, opcode: u32, payload: &[u8]) -> std::io::Result<()> {
    let frame = encode_ipc_frame(opcode, payload);
    f.write_all(&frame)?;
    f.flush()
}

fn wait_pipe_readable(f: &File, min_bytes: u32, timeout_ms: u64) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Pipes::PeekNamedPipe;
    let handle = HANDLE(f.as_raw_handle());
    let start = std::time::Instant::now();
    loop {
        let mut avail = 0_u32;
        let ok = unsafe { PeekNamedPipe(handle, None, 0, None, Some(&mut avail), None).is_ok() };
        if !ok {
            return false;
        }
        if avail >= min_bytes {
            return true;
        }
        if start.elapsed().as_millis() as u64 >= timeout_ms {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn read_frame(f: &mut File) -> Option<(u32, Value)> {
    if !wait_pipe_readable(f, 8, 600) {
        return None;
    }
    let mut hdr = [0_u8; 8];
    f.read_exact(&mut hdr).ok()?;
    let op = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
    let len = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
    if len > 256 * 1024 {
        return None;
    }
    if len > 0 && !wait_pipe_readable(f, len as u32, 600) {
        return None;
    }
    let mut body = vec![0_u8; len];
    f.read_exact(&mut body).ok()?;
    let val = serde_json::from_slice(&body).ok()?;
    Some((op, val))
}
