# Rewind v1.4.5

## What's New

### Highlights
- **Global Mic Status Pill & Audio Chimes**: Added a clickable `Mic On` / `Mic Muted` pill in the top bar with rising/falling audio chimes (`440 Hz <-> 659.25 Hz`), silent config updates (no `"Settings applied"` toast), and `250 ms` UI polling so global mic hotkey toggles reflect right away.
- **Clip Cards & Matching Player Design**: Polished clip cards with soft drop shadows, thumbnail bottom vignettes, hairline borders, and cleaner default titles, and updated the clip player modal (`10px` rounding, `card_bg`, game icon + relative-time header pill, matching video frame) to match the clip cards.
- **Full Replay Length in Fast-Motion CQP Games**: Raised CQP ring buffer byte headroom (`115% -> 300%`) so high-bitrate games like Rocket League keep the full configured replay duration instead of evicting down to 10–20 seconds.
- **Bloxstrap & Fishstrap Detection Fix**: Excluded `bloxstrap` and `fishstrap` launcher/splash windows from game detection so Rewind locks onto `RobloxPlayerBeta.exe` instead of reverting to Desktop.

### Capture, Media & Playback Fixes
- **Capture & Audio**: Fixed NV12 slot double-allocation race on capture resize, mirrored silent mono mic channels, added retry for empty voice/music audio streams, and fixed `save_clip_immediate` fallback target and dimensions.
- **Remux, Transcode & Player**: Fixed in-place MP4 trim sharing violations on Windows, routed `9:16` trims away from lossless remux, synced segment/audio offsets on multi-cut MP4 edits, decoded only the `[start, end]` audio window for Discord `< 20 MB` exports, aborted stale seeks during scrubbing, fixed `SyncMfReader` RGB32 byte-stride handling, and fixed COM `CoUninitialize` cleanup.
- **Voice Trigger**: Kept microphone retry active on startup failure, fixed SAPI `WAIT_FAILED` spin, freed `ev.lParam` for all SAPI events, and supported cancelling `tar.bz2` downloads on stop.
- **UI & Translations**: Fixed `PickFolder` blocking the UI thread (`3s -> 120s` async), blocked top-bar raw clicks and `Escape`/`F`/`Delete`/`Space` behind modal confirmation overlays, cached failed avatar decodes, added `WidgetInfo` accessibility labels, and completed German (`de`) and Greek (`el`) translations for onboarding, tour, close notice, and mic pill.

### Security & System Hardening
- **IPC & Installer**: Restricted named-pipe client checks to canonical install-directory executables, cancelled pending `OVERLAPPED` I/O before stack cleanup on pipe stop/timeout, resolved system tools (`curl.exe`, `tar.exe`, `reg.exe`, `schtasks.exe`, `taskkill.exe`, `powershell.exe`) via `System32`, replaced `cmd.exe /C` uninstaller string interpolation with PowerShell `-LiteralPath`, added `HKCU\...\Run` startup fallback, and removed permanent `remove_file` fallback from Recycle Bin deletion.
- **Updater & Icons**: Rejected `@` userinfo and invalid ports in GitHub release URLs, enforced `--proto =https --proto-redir =https`, prioritized exact installer checksum matches, and allowed `discord.com` / `cdn.discordapp.com` icon fetches.

## Installation & Verification
- Download and run **`Rewind-Setup-x64.exe`** below to install or update (or `Rewind-Setup-x64.exe --silent` for unattended install).
- **Note**: Binaries are unsigned (Windows SmartScreen prompt expected) and in-app updates are verified by SHA-256 digest only.
- **Checksums**: See attached `Rewind-Setup-x64.exe.sha256` and `Rewind-Setup-x64.exe.md5`.
