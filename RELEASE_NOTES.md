# Rewind v1.7.3

Rewind v1.7.3 fixes built-in player playback freezes and playhead jitter, makes the Snipping Tool launch reliably from its hotkey and the "Take Snip" button, and removes all administrator/UAC requirements.

## Bug Fixes
- **Built-in Player Freezes & Playhead Jitter**: The player now preloads and maintains a 4-8 frame decode queue fed by the decoder thread without blocking UI renders or stalling `ReadSample`. The master clock and reported playhead are strictly monotonic during normal playback (only seeking/scrubbing or loop wrap can jump backward), out-of-order or missing audio/video PTS are handled cleanly, and the UI keeps repainting while playing.
- **Snipping Tool Launch Failures**: `rewind-snip.exe` is now built and packaged into `Rewind-Setup-x64.exe`. Missing or failed launches surface a visible error event/toast instead of failing silently. Startup early-exits are fixed or logged: mutex creation failure, bitmap allocation on multi-GPU/RDP/HDR setups (32-bpp DIBSection fallback), window class/window creation failures, and foreground/topmost activation.
- **No Administrator Rights / UAC**: Removed the daemon's `runas` self-relaunch so Rewind always starts at normal user integrity. "Start with Windows" now uses a per-user `HKCU\...\Run` entry at normal privileges and removes the legacy `\RewindCaptureDaemon` highest-privilege scheduled task. The installer no longer uses an elevated `taskkill` fallback and no longer shows a UAC prompt. The IPC pipe remains Medium integrity (no-write-up).
- **Installer Target Detection**: Setup now prefers the recorded installation (`Uninstall\Rewind\InstallLocation` and `%LOCALAPPDATA%\Programs\Rewind`) before its own folder, so running setup from a build/dist folder upgrades the real install instead of installing into that folder.

## Notes
- Clip hotkeys and the Snipping Tool hotkey are blocked by Windows while an elevated (administrator) game window has focus; running games normally avoids this.
- Binaries remain unsigned (SmartScreen prompt expected). In-app updates verify SHA-256 and launch the new installer.

## Installation & Verification
- Download and run **`Rewind-Setup-x64.exe`** to install or update (or `Rewind-Setup-x64.exe --silent` for unattended install).
- **Checksums**: See attached `Rewind-Setup-x64.exe.sha256` and `Rewind-Setup-x64.exe.md5`.
