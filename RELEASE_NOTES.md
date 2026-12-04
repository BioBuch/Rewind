# Rewind v1.4.3

## What's New
- **Save Trim & Trim Editor**: Raised `TrimClip` IPC timeout to 180 s with library registration error reporting and failed-output cleanup, added 7 px playhead magnet snapping on trim handles, and added live video preview scrubbing (with playback pause during hold) while dragging trim handles.
- **Windowed Game Capture**: Added direct Windows Graphics Capture window capture when playing in windowed mode, with automatic monitor fallback on minimize/fullscreen and pipeline reopen on window close.
- **Discord Export, AV1 & Audio Fallback**: Added `P010` and `RGB32` (`BGRA`) decode fallbacks in the Discord transcoder, gated `AV1` hardware support on having both hardware encoder and decoder, replaced the >20% library prune abort with an all-missing check plus thumbnail cache invalidation, and added automatic system-audio fallback when per-app game audio capture is unavailable.

## Installation & Verification
- Download and run **`Rewind-Setup-x64.exe`** below to install or update (or `Rewind-Setup-x64.exe --silent` for unattended install).
- **Note**: Binaries are unsigned (Windows SmartScreen prompt expected) and in-app updates are verified by SHA-256 digest only.
- **Checksums**: See attached `Rewind-Setup-x64.exe.sha256` and `Rewind-Setup-x64.exe.md5`.
