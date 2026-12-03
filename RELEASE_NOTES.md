# Rewind v1.4.2

## What's New
- **Clip Navigation & Fullscreen**: Added clean left/right clip navigation arrows (with localized hover tooltips) in both modal and fullscreen playback, `ArrowLeft`/`ArrowRight` navigation in fullscreen, `F11`/`Esc` borderless app fullscreen, unsaved-edits guard across clip switches, and smooth cross-clip switching without backdrop blur flicker.
- **Discord 20 MB Export**: Raised the Discord export cap from 10 MB to 20 MB with automatic multi-pass bitrate and resolution scaling.
- **Reliable Window & Top-Bar Controls**: Fixed header pill click handling, outer window position vs client-size persistence, `SPI_GETWORKAREA` bounds clamping, and minimized/fullscreen exit guards.
- **Fast Explorer Reveal**: **Show in folder** now selects clips directly via `SHOpenFolderAndSelectItems` off the UI thread.
- **Import, Metadata & Auto-Prune**: Fixed library imports when >20% of rows are missing, added version-1 `mvhd`/`mdhd` duration parsing and automatic metadata healing, skipped probing non-MP4 files, deduplicated repeated folder imports, raised import IPC timeout to 60 s, and added background auto-pruning of deleted clips.
- **Capture, Storage & Installer**: Added 64-bit `mdat` (>4 GiB clips), `MF_E_BUFFERTOOSMALL` retry, `moov`-only metadata probing, bounded recording spool (`512` packets) with validated reads, active GPU encoder capacity probing/gating with a **Re-check** button, `ABOVE_NORMAL` capture thread priority, wired custom voice-trigger phrases, turned **Auto-Delete Oldest Clips** off by default, and added `--silent`/`--quiet`/`/S` installer flags (ready for `winget`).

## Installation & Verification
- Download and run **`Rewind-Setup-x64.exe`** below to install or update (or `Rewind-Setup-x64.exe --silent` for unattended install).
- **Note**: Binaries are unsigned (Windows SmartScreen prompt expected) and in-app updates are verified by SHA-256 digest only.
- **Checksums**: See attached `Rewind-Setup-x64.exe.sha256` and `Rewind-Setup-x64.exe.md5`.
