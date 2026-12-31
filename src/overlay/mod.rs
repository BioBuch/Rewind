pub mod controller;
pub mod keystrokes;
pub mod win32_toast;

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use crate::config::{OverlayConfig, OverlayMode};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP, WM_QUIT};

pub(crate) const WM_APP_OVERLAY_CMD: u32 = WM_APP + 42;

pub const DOT_SAVED: [u8; 3] = [0x22, 0xC5, 0x5E];
pub const DOT_RECORDING: [u8; 3] = [0xF4, 0x36, 0x30];
pub const DOT_STOPPED: [u8; 3] = [0x99, 0x99, 0x99];

#[derive(Debug, Clone)]
pub(crate) enum OverlayCommand {
    Show {
        title: String,
        subtitle: Option<String>,
        dot_rgb: [u8; 3],
    },
    UpdateConfig(OverlayConfig),
}

pub type NativeToastCallback = Arc<dyn Fn(&str, &str) + Send + Sync>;

pub struct OverlayHandle {
    tx: SyncSender<OverlayCommand>,
    hwnd_raw: Arc<AtomicIsize>,
    config: std::sync::Mutex<OverlayConfig>,
    native_cb: Option<NativeToastCallback>,
    join: Option<JoinHandle<()>>,
}

impl OverlayHandle {
    pub fn spawn(config: OverlayConfig, native_cb: Option<NativeToastCallback>) -> Self {
        let norm = config.normalized();
        let (tx, rx) = mpsc::sync_channel::<OverlayCommand>(16);
        let hwnd_raw = Arc::new(AtomicIsize::new(0));
        let hwnd_clone = hwnd_raw.clone();
        let cfg_clone = norm.clone();

        let join = thread::Builder::new()
            .name("rewind-overlay".to_owned())
            .spawn(move || {
                win32_toast::run_overlay_thread(cfg_clone, rx, hwnd_clone);
            })
            .ok();

        Self {
            tx,
            hwnd_raw,
            config: std::sync::Mutex::new(norm),
            native_cb,
            join,
        }
    }

    pub fn show(
        &self,
        title: impl Into<String>,
        subtitle: Option<String>,
        dot_rgb: [u8; 3],
    ) {
        let title_str = title.into();
        let mode = self
            .config
            .lock()
            .map(|g| g.mode)
            .unwrap_or(OverlayMode::CustomOverlay);
        match mode {
            OverlayMode::Disabled => {}
            OverlayMode::NativeToast => {
                if let Some(cb) = &self.native_cb {
                    cb(&title_str, subtitle.as_deref().unwrap_or(""));
                }
            }
            OverlayMode::CustomOverlay => {
                let _ = self.tx.try_send(OverlayCommand::Show {
                    title: title_str,
                    subtitle,
                    dot_rgb,
                });
                self.wake_window(WM_APP_OVERLAY_CMD);
            }
        }
    }

    pub fn update_config(&self, config: OverlayConfig) {
        let norm = config.normalized();
        if let Ok(mut g) = self.config.lock() {
            *g = norm.clone();
        }
        let _ = self.tx.try_send(OverlayCommand::UpdateConfig(norm));
        self.wake_window(WM_APP_OVERLAY_CMD);
    }

    pub fn shutdown(&mut self) {
        let raw = self.hwnd_raw.swap(0, Ordering::AcqRel);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(HWND(raw as *mut _), WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }

    fn wake_window(&self, msg: u32) {
        let raw = self.hwnd_raw.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(HWND(raw as *mut _), msg, WPARAM(0), LPARAM(0));
            }
        }
    }
}

impl Drop for OverlayHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}
