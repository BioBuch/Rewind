<div align="center">

<img src="assets/icon_blue.png" alt="Rewind" width="96" />

# Rewind

**A fast, local-only clipping software for Windows 11.**

[![Release](https://img.shields.io/github/v/release/BioBuch/Rewind?label=latest)](https://github.com/BioBuch/Rewind/releases)
[![Discord](https://img.shields.io/badge/Discord-Join-5865F2?logo=discord&logoColor=white)](https://discord.gg/HfXe7dwFXV)
[![Ko-fi](https://img.shields.io/badge/Support-Ko--fi-FF5E5B?logo=ko-fi&logoColor=white)](https://ko-fi.com/rewindapp)
[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](LICENSE)

</div>

---

Rewind captures your gameplay in the background using a rolling RAM buffer — and lets you toggle manual game or screen recording anytime — saving crisp, synchronized MP4/MKV clips without cloud accounts, telemetry, or heavy overlays.

## Screenshots

<p align="center">
  <img src="docs/screenshots/home.png" alt="Rewind Home & Game Decks" width="49%" />
  <img src="docs/screenshots/library.png" alt="Rewind Clip Library" width="49%" />
</p>
<p align="center">
  <img src="docs/screenshots/settings.png" alt="Rewind Capture & Quality Settings" width="32%" />
  <img src="docs/screenshots/audio.png" alt="Rewind Dual-Track Audio Settings" width="32%" />
  <img src="docs/screenshots/personalization.png" alt="Rewind Personalization & Themes" width="32%" />
</p>

## Memory Footprint

Unlike Electron or Overwolf-based clippers, Rewind splits into a tiny native Rust tray daemon and an ephemeral `egui` UI that exits completely (`0 MB` UI RAM) when closed:

```text
Rewind (Measured, UI closed)   ███                  ~64 MB
NVIDIA ShadowPlay              ███████████          150 – 350 MB
Overwolf / Outplayed           ███████████████      200 – 500 MB  (500–1,000+ MB active)
AMD Adrenalin / ReLive         ████████████████     300 – 500 MB  (Instant Replay active)
Medal.tv (Electron)            ██████████████████   300 – 600 MB  (700–1,000 MB active)
SteelSeries GG / Moments       ██████████████████   300 – 600 MB  (600–1,200 MB active)
OBS Studio                     ████████████████████ 400 – 1,000+ MB
```

<sub>Rewind measured on Windows 11 x64 (`64.4 MB` daemon RAM during active `1080p 60fps HEVC` desktop capture; UI = `0 MB` when closed). Competitor figures reflect typical user-reported idle/background ranges and vary with buffer settings and plugins.</sub>

## Features

### Capture & Performance
- **Zero-Lag RAM Ring Buffer** — Keeps the last `15s`–`5m` in system RAM (`64–768 MB` budget) so your SSD isn't constantly worn down by temp writes.
- **Zero-Copy GPU Capture & Encoding** — Captures via **Windows Graphics Capture (`WGC`)** and **DXGI Desktop Duplication** with automatic alt-tab/display recovery, keeping frames on the GPU (`D3D11` → `Media Foundation`, zero CPU readback) with `OPTIMAL_QUALITY` color conversion and default **GPU CAS Sharpening** for **NVIDIA (`NVENC`)**, **AMD (`AMF`)**, and **Intel (`QuickSync`)** in `HEVC`, `AV1`, or `H.264` up to `4K 120fps`.
- **GPU CAS Sharpening** — Optional Direct3D 11 Contrast-Adaptive Sharpening compute shader (`Light` / `Medium`) applied directly on the GPU before encoding.
- **Toggle Manual Game & Screen Recording** — Start/stop continuous recording anytime from the top bar (`Rec`), global hotkey (`F10`), or tray menu with rising/falling start/stop audio chimes. Packets spool directly to disk so long recordings keep RAM usage flat.
- **Post-Clip Reaction Buffer** — Add `+5s`, `+10s`, or `+15s` after pressing your save hotkey so you never cut off your friends' reactions.
- **Hook-Free Game Detection** — Detects active games via foreground window titles and classes (`SetWinEventHook`) only. Never opens game process handles, reads memory, or injects overlay DLLs. Supports custom/ignored game lists and manual `Desktop` capture.

### Audio, Editing & Sharing
- **Multi-Track Audio Splitting (Game + Mic)** — Captures WASAPI system loopback and microphone in lockstep with per-device selection, independent volume sliders, global mic-mute hotkey (`Ctrl+M`), and **separate Game + Mic audio tracks** in `.mp4`/`.mkv` for editing.
- **1-Click Discord `< 10 MB` Export** — Automatically calculates bitrate, resolution, and framerate to compress any clip (or trimmed range) strictly under Discord's `10 MB` free upload limit.
- **Lossless Quick Trim, Clip Editor & `9:16` Vertical** — Hardware-decoded clip player with frame scrubbing, instant lossless IDR-keyframe MP4 trimming (non-blocking so live replay keeps recording), an opt-in **Clip Editor** (**Settings → Clipping**) to split/cut segments and mute separate `Game Audio` / `Mic` tracks, and a `9:16` vertical export option.

### Library, Design & Zero Bloat
- **Split Tray Daemon + Ephemeral UI** — Pure Rust + `egui` with no Electron, Chromium, Overwolf, or bundled `ffmpeg.exe`. Closing the window exits the UI completely (`0 MB` UI RAM) while the tray daemon stays active.
- **SQLite Clip Library & Auto-Cleanup** — Auto-generated thumbnails, per-game folders, search, sorting, favorites, collections, an 8-second **Undo Delete** (sends purged clips to the Windows Recycle Bin), and automatic cleanup of oldest non-favorite clips at your storage limit.
- **Custom Looks, Game Covers, Hotkeys & Discord RPC** — Set a custom wallpaper with blur/brightness and auto-extracted accent colors, upload custom `Your Games` covers or pull official SteamGridDB game covers + icons, bind layout-independent Win32 hotkeys (including **Toggle Instant Replay**, international layouts, Numpad, media keys), show live status on Discord Rich Presence, and update in one click from GitHub Releases.

## How Rewind Compares

| Feature | Rewind | Medal / Outplayed | ShadowPlay / ReLive | OBS Studio |
| :--- | :---: | :---: | :---: | :---: |
| **100% Local, Free & Open Source** | ✅ GPL-3.0 | ❌ Ads / Paywalls | ❌ Proprietary | ✅ GPL-2.0 |
| **Any GPU (`NVENC` / `AMF` / `QSV`)** | ✅ | ✅ | ❌ Vendor-locked | ✅ |
| **Zero-Copy GPU Capture Pipeline** | ✅ `D3D11` → `MFT` | ⚠️ | ✅ | ✅ |
| **Multi-Track Audio (Game + Mic)** | ✅ Separate tracks | ⚠️ | ✅ | ✅ |
| **No Electron / Overwolf Bloat** | ✅ Native Rust | ❌ | ✅ | ✅ |
| **RAM Ring Buffer + Manual Recording** | ✅ | ⚠️ Disk-only | ✅ | ✅ |
| **1-Click Discord `< 10 MB` Export** | ✅ | ❌ Paid / Cloud | ❌ | ❌ |
| **Built-in Library & Lossless Trim** | ✅ | ✅ | ⚠️ Basic | ❌ |
| **No DLL / Overlay Injection** | ✅ | ❌ | ⚠️ Overlay | ⚠️ Game Capture |

## Install

1. Download **`Rewind-Setup-x64.exe`** from [Releases](https://github.com/BioBuch/Rewind/releases/latest).
2. Run the installer and click **Install**.
3. Answer the quick first-run setup questions and follow the short interactive tour.

> [!NOTE]
> Windows SmartScreen may show an unknown-publisher warning on `Rewind-Setup-x64.exe` because the release binary is not yet code-signed.

**Requirements:** Windows 11 (x64) and a DirectX 11 GPU with hardware video encoding (`NVIDIA`, `AMD`, or `Intel`).

## Build from Source

Requires Rust (MSVC toolchain) and Windows SDK build tools:

```powershell
git clone https://github.com/BioBuch/Rewind.git
cd Rewind
cargo build --release --bin rewind --bin rewind-daemon
cargo build --release --bin Rewind-Setup
```

Run tests with:

```powershell
cargo test --lib --bins
```

## Code Signing Policy

Free code signing is provided by [SignPath.io](https://signpath.io), using a certificate by the [SignPath Foundation](https://signpath.org).

- **Committers and Reviewers:** [BioBuch](https://github.com/BioBuch)
- **Approvers:** [BioBuch](https://github.com/BioBuch)
- **Build Provenance:** Official release binaries (`rewind.exe`, `rewind-daemon.exe`, `Rewind-Setup-x64.exe`) are built exclusively on GitHub-hosted Actions runners (`windows-latest`) directly from this repository.

## Disclaimer

Rewind only captures the desktop display using standard Windows APIs (`WGC` / `DXGI Desktop Duplication`) and never reads game memory, injects DLLs, or hooks DirectX. However, because third-party kernel anti-cheats (such as Riot Vanguard or Easy Anti-Cheat) operate at their own discretion and release binaries are currently unsigned, **use Rewind at your own risk — Rewind and its contributors are not responsible for any game or account bans.**

> [!TIP]
> For games protected by Riot Vanguard or BattlEye, use **Borderless Windowed** mode if Exclusive Fullscreen records a black screen.

All product names, logos, and brands are property of their respective owners.

## AI Assistance

AI coding tools were used to assist with development. All AI-assisted code and changes are reviewed and verified by a human ([BioBuch](https://github.com/BioBuch)) before being added to the repository.

## Support & License

- Support Rewind on [Ko-fi](https://ko-fi.com/rewindapp).
- Licensed under the [GNU General Public License v3.0](LICENSE).
