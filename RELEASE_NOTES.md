# Rewind v1.5.1

## What's New

### Capture & Game Isolation
- **Game-Only Window Capture**: `Auto (Active Game)` and `Auto-Switch to Game` now capture only the game window via WGC (including borderless/fullscreen and alt-tab), while `Desktop` captures the full monitor.
- **No Black-Screen Game Clips**: Added automatic 1s DXGI Desktop Duplication fallback when WGC receives 0 frames from protected/anti-cheat windows, and prevented black fallback textures from locking `has_valid_nv12`.
- **Alt-Tab / Minimize Buffer Protection**: Ignored `<320x240` minimized WGC resize events (e.g. `160x28`) so alt-tabbing no longer kills the hardware encoder or truncates replay buffers to 1s.
- **Clean Source Switching**: Switching capture sources (`Desktop -> Auto/Game`) now clears the replay ring buffer so pre-switch desktop footage never leaks into game clips.

### Playback, Editor & Export
- **Fixed AV1 Aspect Ratio Metadata**: `trim_mp4` now ensures a `1:1` `pasp` box on trimmed/exported clips so editors like CapCut don't squish `1920x1080` AV1 clips.
- **Next-Clip on Delete**: Deleting a clip inside the player modal (`Delete` button or `Del` key) now advances to the next clip instead of returning to the library.
- **Clip Aspect Ratio Setting**: Added **Keep Original** / **Stretch 16:9** toggle under **Clipping** settings for player and fullscreen playback.
- **Build Hygiene**: Cleared compiler warnings in `player.rs` and `ui.rs`.

## Installation & Verification
- Download and run **`Rewind-Setup-x64.exe`** below to install or update (or `Rewind-Setup-x64.exe --silent` for unattended install).
- **Note**: Binaries are unsigned (Windows SmartScreen prompt expected) and in-app updates are verified by SHA-256 digest only.
- **Checksums**: See attached `Rewind-Setup-x64.exe.sha256` and `Rewind-Setup-x64.exe.md5`.
