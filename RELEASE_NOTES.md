# Rewind v1.7.1

A bug-fix release addressing the issues reported after `v1.7.0`, alongside the first **Auto Clip (Alpha)** preview and **Medal** theme polish.

## Bug Fixes
- **AV1 Hardware Encoder Detection**: Fixed AV1 showing as unavailable on systems that already supported AV1 hardware encoding by probing the hardware encoder MFT directly without requiring the AV1 Video Extension decoder.
- **H.264 Encoding & Green Top Line**: Fixed odd-sized window captures rebuilding the D3D11 VideoProcessor every frame, tuned CQP/rate-control caps and GOP settings to eliminate heavy macroblocking, and wired `MF_MT_MINIMUM_DISPLAY_APERTURE` `crop_y` + NV12 UV bounds checks to remove the green top line during playback.
- **Full-Duration Replay Clips (Rocket League & High-Res)**: Updated the daemon ring-buffer byte budget once actual capture dimensions are known so high-resolution or 120 fps sessions no longer truncate replays down to ~1 second.
- **Game Icons vs. Easy Anti-Cheat**: Expanded UE4/UE5 `Binaries/Win64` executable scanning and parent-directory checks so games launching via `start_protected_game.exe` resolve their real game icon instead of the EAC icon, with zero-key public fallbacks for popular titles.
- **FiveM Fullscreen Exclusive Detection**: Fixed FiveM window matching so Fullscreen Exclusive and borderless sessions are detected and clipped reliably.
- **10-Minute Encode Cap + Unlimited Lossless Trim**: Disabled re-encoding presets (`Discord < 20 MB`, `Custom Cap`, `H.264 Compatible`) on segments over 10 minutes without leaving the progress bar stuck at `0%`, while keeping lossless **Original Quality** trimming working at any video length.
- **Settings → Games Alignment**: Matched control heights, `6px` rounding, and proportional row widths across `Recognized Game Executables` and `Ignored Executables & Apps`.

## New: Auto Clip (Alpha)
- **Event-Driven Highlights**: Automatically saves clips from universal audio excitement peaks, **CS2 / Dota 2** local GSI, **League of Legends** Live Client API, and **Rocket League / Minecraft** log watchers with configurable merge windows and cooldowns.
- **Dedicated Settings & Top-Bar Status**: Added **Settings → Auto Clipping** with per-game event toggles and a live top-bar status indicator (`Off`, `Paused`, `Listening`, `Triggered`).
- **Low-Overhead & Anticheat-Safe**: Polls only the active game's sanctioned local endpoint/log (zero memory reading, zero DLL/hook injection, enforced by automated regression checks).

## Medal Theme Polish
- **Recorder Popover**: Unified top-left source status (`Recorder Disabled` / `Waiting For Game` / `Desktop` / active game) with a Medal-style Recorder popover featuring live multi-monitor preview cards, instant Display 2 switching, `Stop Desktop Capture`, and a inline Microphone Source selector + waveform mute toggle.
- **Icons, Chrome & Controls**: Updated Medal top bar (`48px`), left sidebar (`52px`), solid/geometric Medal icons, bordered action/split buttons, borderless red Trash button, and `36px` dropdown inputs.

## Installation & Verification
- Download and run **`Rewind-Setup-x64.exe`** to install or update (or `Rewind-Setup-x64.exe --silent` for unattended install).
- **Note**: Binaries are unsigned (Windows SmartScreen prompt expected) and in-app updates are verified by SHA-256 digest only.
- **Checksums**: See attached `Rewind-Setup-x64.exe.sha256` and `Rewind-Setup-x64.exe.md5`.
