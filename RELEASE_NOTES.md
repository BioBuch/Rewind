# Rewind v1.5.5

## What's Changed

### 120 fps Capture & Pacing
- **1 ms timer resolution & spin-wait pacing**: Added `timeBeginPeriod(1)` / `timeEndPeriod(1)`, raised the video capture thread priority (`THREAD_PRIORITY_ABOVE_NORMAL`), and added a sub-millisecond spin tail on `HighResTimer` to stop `15.6 ms` Windows tick overshoot.
- **WGC & MFT 120 Hz throughput**: Enabled `SetMinUpdateInterval(0)` on WGC monitor/window capture sessions, enabled low-latency mode and `QualityVsSpeed = 50` in CBR mode, and updated `probe_encode_budget` to benchmark at `120 fps` with the high-resolution timer.
- **Smarter budget fallback**: `downgrade_to_encode_budget` now prefers `1080p120` / `720p120` when targeting `120 fps`, never upgrades resolution above the current setting, and includes `1080p30` / `720p60` / `720p30`.
- **Static-frame GPU surface safety**: Repeated idle frames now copy into a separate free NV12 pool slot instead of reusing an unlocked slot while the encoder reads it.

### Audio, Recorder, Muxer & Player
- **Monotonic audio PTS**: Prevented `push_paced_pcm` from jumping backwards when the audio clock drifts ahead of QPC, and fixed `open_microphone` fallback retry using the wrong device handle.
- **Spool & muxer reliability**: Removed leaked temp `.spool` files on `read_spool_packets` errors, moved `prev_vid_ticks` advancement after empty-NAL checks to avoid A/V drift, and guarded muted-range `silent_aac` writes so `sowt` PCM tracks receive zeroed PCM instead of AAC bytes.
- **Player audio preload**: Allowed paused, buffer-full player workers to poll `audio_rx` every `50 ms` so waveforms and tracks finish loading.

### Library, Installer, Daemon & UI
- **Library path & quota accuracy**: Normalized `\\?\` / `\\?\UNC\` prefixes in `is_under_root` and `enforce_quota`, and restricted quota eviction to the active `clips_root` using actual on-disk file sizes.
- **Daemon & installer hardening**: Locked `packet_sink` before mutating recording state in `toggle_recording`, returned metadata errors on overwrite trims, fixed `TRAY_HWND` shutdown race, read install location before deleting uninstall registry keys, and stopped 12s uninstall hang when the daemon refuses shutdown.
- **UI & background fixes**: Stopped `F11` hotkey rebinding from toggling fullscreen on the same frame, routed context-menu labels through `tr_ui`, stopped infinite 5s retry loops on unplayable background videos, cached failed window-icon updates, prevented `on_exit` from saving bogus minimized window sizes, and made `save_png_atomic` temp filenames thread-safe.

## Installation & Verification
- Download and run **`Rewind-Setup-x64.exe`** below to install or update (or `Rewind-Setup-x64.exe --silent` for unattended install).
- **Note**: Binaries are unsigned (Windows SmartScreen prompt expected) and in-app updates are verified by SHA-256 digest only.
- **Checksums**: See attached `Rewind-Setup-x64.exe.sha256` and `Rewind-Setup-x64.exe.md5`.
