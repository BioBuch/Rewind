use std::io::Read;
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::thread::{self, JoinHandle};

use super::PixelRect;

const MAX_STDERR_BYTES: usize = 64 * 1024;

fn drain_bounded<R: Read>(mut reader: R, cap: usize) -> String {
    let mut kept = Vec::new();
    let mut buf = [0_u8; 4096];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let room = cap.saturating_sub(kept.len());
                if room > 0 {
                    kept.extend_from_slice(&buf[..n.min(room)]);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&kept).into_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
}

pub fn probe_video(path: &Path) -> Result<VideoInfo, String> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .map_err(|e| format!("run ffprobe: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "ffprobe failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next().unwrap_or("").trim();
    let mut parts = line.split(',');
    let width = parts
        .next()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .ok_or_else(|| "ffprobe: no video width".to_string())?;
    let height = parts
        .next()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .ok_or_else(|| "ffprobe: no video height".to_string())?;
    if width == 0 || height == 0 {
        return Err("ffprobe: empty video size".to_string());
    }
    Ok(VideoInfo { width, height })
}

pub struct FrameReader {
    child: Child,
    stdout: ChildStdout,
    stderr_thread: Option<JoinHandle<String>>,
    pub width: u32,
    pub height: u32,
    frame_bytes: usize,
    finished: bool,
}

impl FrameReader {
    pub fn next_frame(&mut self) -> Result<Option<Vec<u8>>, String> {
        let mut buf = vec![0_u8; self.frame_bytes];
        let mut filled = 0;
        while filled < self.frame_bytes {
            match self.stdout.read(&mut buf[filled..]) {
                Ok(0) => {
                    if filled == 0 {
                        self.finish()?;
                        return Ok(None);
                    }
                    return Err(format!("short frame: {filled} of {} bytes", self.frame_bytes));
                }
                Ok(n) => filled += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(format!("read ffmpeg output: {e}")),
            }
        }
        Ok(Some(buf))
    }

    fn finish(&mut self) -> Result<(), String> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        let status = self
            .child
            .wait()
            .map_err(|e| format!("wait for ffmpeg: {e}"))?;
        let err = self
            .stderr_thread
            .take()
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();
        if status.success() {
            Ok(())
        } else {
            Err(format!("ffmpeg failed ({status}): {}", err.trim()))
        }
    }
}

impl Drop for FrameReader {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        if let Some(handle) = self.stderr_thread.take() {
            let _ = handle.join();
        }
    }
}

pub fn open_crop_stream(path: &Path, crop: PixelRect, fps: f64) -> Result<FrameReader, String> {
    let crop = super::even_crop(crop).ok_or_else(|| "crop area is empty".to_string())?;
    if !(fps > 0.0 && fps.is_finite()) {
        return Err("fps must be positive".to_string());
    }
    let filter = format!(
        "fps={fps},crop={}:{}:{}:{}",
        crop.w, crop.h, crop.x, crop.y
    );
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args([
            "-an",
            "-sn",
            "-vf",
            &filter,
            "-f",
            "rawvideo",
            "-pix_fmt",
            "bgra",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("run ffmpeg: {e}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "ffmpeg stdout missing".to_string())?;
    let stderr_thread = child.stderr.take().map(|stderr| {
        thread::spawn(move || drain_bounded(stderr, MAX_STDERR_BYTES))
    });
    let frame_bytes = (crop.w as usize)
        .checked_mul(crop.h as usize)
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| "crop is too large".to_string())?;
    Ok(FrameReader {
        child,
        stdout,
        stderr_thread,
        width: crop.w,
        height: crop.h,
        frame_bytes,
        finished: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drain_bounded_reads_all_bytes_without_exceeding_cap() {
        let data = vec![b'e'; 200_000];
        let mut cursor = std::io::Cursor::new(data);
        let out = drain_bounded(&mut cursor, 1024);
        assert_eq!(out.len(), 1024);
        assert_eq!(cursor.position(), 200_000);
    }
}
