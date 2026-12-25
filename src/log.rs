use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

const MAX_LOG_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Error,
    Warn,
    Info,
}

impl Level {
    fn tag(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warn => "WARN",
            Self::Info => "INFO",
        }
    }
}

struct LogState {
    file_path: PathBuf,
    file: Option<File>,
    bytes_written: u64,
}

static LOG_STATE: OnceLock<Mutex<LogState>> = OnceLock::new();

fn open_log_file(path: &PathBuf) -> (Option<File>, u64) {
    if let Ok(meta) = std::fs::metadata(path) {
        if meta.len() >= MAX_LOG_BYTES {
            let old = path.with_extension("log.old");
            let _ = std::fs::remove_file(&old);
            let _ = std::fs::rename(path, &old);
        }
    }
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let file = OpenOptions::new().create(true).append(true).open(path).ok();
    (file, size)
}

pub fn append_rotating(path: &std::path::Path, max_bytes: u64, line: &str) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if std::fs::metadata(path).is_ok_and(|m| m.len() > max_bytes) {
        let old = path.with_extension("log.old");
        let _ = std::fs::remove_file(&old);
        let _ = std::fs::rename(path, &old);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(line.as_bytes());
    }
}

fn state() -> &'static Mutex<LogState> {
    LOG_STATE.get_or_init(|| {
        let dir = crate::config::AppConfig::app_data_dir();
        let _ = std::fs::create_dir_all(&dir);
        let file_path = dir.join("rewind.log");
        let (file, bytes_written) = open_log_file(&file_path);
        Mutex::new(LogState {
            file_path,
            file,
            bytes_written,
        })
    })
}

fn unix_secs_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn write_entry(level: Level, target: &str, msg: &str) {
    let line = format!("[{}][{}][{}] {}\n", unix_secs_now(), level.tag(), target, msg);
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    if guard.file.is_none() || guard.bytes_written >= MAX_LOG_BYTES {
        guard.file = None;
        let (file, size) = open_log_file(&guard.file_path);
        guard.file = file;
        guard.bytes_written = size;
    }
    if let Some(f) = guard.file.as_mut() {
        if f.write_all(line.as_bytes()).is_ok() {
            let _ = f.flush();
            guard.bytes_written = guard.bytes_written.saturating_add(line.len() as u64);
        } else {
            guard.file = None;
        }
    }
}

pub fn error(target: &str, msg: &str) {
    write_entry(Level::Error, target, msg);
}

pub fn warn(target: &str, msg: &str) {
    write_entry(Level::Warn, target, msg);
}

pub fn info(target: &str, msg: &str) {
    write_entry(Level::Info, target, msg);
}

pub fn install_panic_hook(component: &'static str) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".to_owned());
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_owned()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_owned()
        };
        error(component, &format!("PANIC at {loc}: {msg}"));
        prev(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_logs_stop_growing() {
        let dir = std::env::temp_dir().join(format!("rewind_log_{}", std::process::id()));
        let path = dir.join("encoder_diag.log");
        for _ in 0..500 {
            append_rotating(&path, 1000, "one line of forty characters in the log\n");
        }
        let size = |p: &std::path::Path| std::fs::metadata(p).unwrap().len();
        assert!(size(&path) <= 1040);
        assert!(size(&dir.join("encoder_diag.log.old")) <= 1040);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tests_never_touch_the_real_data_folder() {
        let dir = crate::config::AppConfig::app_data_dir();
        assert!(dir.starts_with(std::env::temp_dir()), "{}", dir.display());
    }
}
