use std::io::Read;
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};

use super::PixelRect;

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
        if status.success() {
            Ok(())
        } else {
            let mut err = String::new();
            if let Some(mut stderr) = self.child.stderr.take() {
                let _ = stderr.read_to_string(&mut err);
            }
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
    let frame_bytes = (crop.w as usize)
        .checked_mul(crop.h as usize)
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| "crop is too large".to_string())?;
    Ok(FrameReader {
        child,
        stdout,
        width: crop.w,
        height: crop.h,
        frame_bytes,
        finished: false,
    })
}
