<div align="center">

<img src="assets/icon_blue.png" alt="Rewind" width="96" />

# Rewind

**Rewind Clipper — a fast, local-only game clipper and clipping software for Windows 11.**

[![Release](https://img.shields.io/github/v/release/BioBuch/Rewind?label=latest)](https://github.com/BioBuch/Rewind/releases)
[![Discord](https://img.shields.io/badge/Discord-Join-5865F2?logo=discord&logoColor=white)](https://discord.gg/HfXe7dwFXV)
[![Ko-fi](https://img.shields.io/badge/Support-Ko--fi-FF5E5B?logo=ko-fi&logoColor=white)](https://ko-fi.com/rewindapp)
[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](LICENSE)

</div>

---

Rewind captures your gameplay in the background using a rolling RAM buffer — and lets you toggle manual game or screen recording anytime — saving crisp, synchronized MP4/MKV clips without cloud accounts, telemetry, or heavy overlays.

**Requirements:** Windows 11 (x64); a GPU with NVIDIA NVENC, AMD AMF, or Intel QuickSync for hardware encoding; ~78 MB daemon working set at 1080p60 HEVC desktop capture (scales with active game motion and buffer length up to 48 MB–4 GB); no kernel driver install; runs as a normal user app with no administrator rights or UAC prompt (clip hotkeys are blocked by Windows while an elevated game window has focus).

**What it is not:** No overlay injection, no game-memory reading, no cloud accounts, no telemetry, no bundled `ffmpeg.exe`; release binaries are currently unsigned.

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
Rewind (Measured, UI closed)   ████                 77.5 MB
NVIDIA ShadowPlay              ███████████          150 – 350 MB
Overwolf / Outplayed           ███████████████      200 – 500 MB  (500–1,000+ MB active)
AMD Adrenalin / ReLive         ████████████████     300 – 500 MB  (Instant Replay active)
Medal.tv (Electron)            ██████████████████   300 – 600 MB  (700–1,000 MB active)
SteelSeries GG / Moments       ██████████████████   300 – 600 MB  (600–1,200 MB active)
OBS Studio                     ████████████████████ 400 – 1,000+ MB
```

<sub>Rewind measured on AMD Ryzen 5 5600X / Radeon RX 580X, Windows 11 IoT Enterprise build 26200, 1080p60 HEVC, 30 s ring buffer full (`77.5 MB` working set, `83.2 MB` private, `1.10%` of one core; UI = `0 MB` when closed). Competitor figures are user-reported idle/background ranges and vary with buffer settings and plugins.</sub>

### Measured Performance (`v1.4.1`)

Measured on `AMD Ryzen 5 5600X` (12 threads) / `AMD Radeon RX 580X` (8135 MB VRAM, AMD AMF) / `15.9 GB RAM` / `Windows 11 build 26200` / `1920×1080 @ 185 Hz`:

| State | Working Set / Private | CPU | Notes |
|---|---|---|---|
| Idle, replay off, UI closed | 36.7 MB / 12.7 MB | — | `idle_off.csv` (cold start median: `10 ms` across 5 runs) |
| Idle, replay on (1080p60 HEVC) | 77.5 MB / 83.2 MB | 1.10% of 1 core | `idle_replay.csv`, 30 s Desktop ring saturated |
| Recording 1080p60 | not measured on this machine | not measured | dropped frames/min not measured here |
| UI open (library idle) / closed | 134.0 MB / 195.1 MB -> 0 MB | 1.40% of 1 core | `ui_playback.csv` (active playback not measured) |

- **Ring buffer budget (`clip_mb × 3.00` CQP / `1.15` CBR + audio + 16 MB, clamped `48 MB–4 GB`) at default 1080p60 HEVC CQP 19.**
- **Encoder probe (`AMD Radeon RX 580X`):** `282.0 MP/s` (`HEVC` + `H.264` hardware supported, `AV1` unsupported; supports 1080p120; 4K120 not verified on this machine).
- **Release binaries (`v1.7.3`):** `rewind.exe` `10.2 MB` (`10,735,104` B), `rewind-daemon.exe` `6.7 MB` (`7,063,552` B), `rewind-snip.exe` `1.5 MB` (`1,566,720` B), installer `13.2 MB` (`13,846,528` B).

## Features

### Capture & Performance
- **Zero-Lag RAM Ring Buffer** — Keeps `15 s`–`5 min` in RAM, with the budget sized automatically from clip length, resolution, and codec (`48 MB–4 GB`, `270 MB` at the 1080p60 HEVC 30 s default) so your SSD isn't constantly worn down by temp writes.
- **Zero-Copy GPU Capture & Encoding** — Captures fullscreen or windowed games via **Windows Graphics Capture (`WGC`)** and **DXGI Desktop Duplication** with automatic alt-tab/minimize recovery, keeping frames on the GPU (`D3D11` → `Media Foundation`, zero CPU readback) with `OPTIMAL_QUALITY` color conversion for **NVIDIA (`NVENC`)**, **AMD (`AMF`)**, and **Intel (`QuickSync`)** in `HEVC`, `AV1`, or `H.264` up to `4K`, `120 fps` when the encoder supports it, with GPU HDR-to-SDR tone mapping, `Native` resolution, and an `Off` / `Auto` / `On` **Low-End / Eco Mode**.
- **GPU CAS Sharpening** — Optional Contrast-Adaptive Sharpening (`Off` by default; `Light` / `Medium` options), applied on the GPU only when downscaling (`1:1` skipped).
- **Toggle Manual Game & Screen Recording** — Start/stop continuous recording anytime from the top bar (`Rec`), global hotkey (`F10`), or tray menu with rising/falling start/stop audio chimes. Packets spool directly to disk so long recordings keep RAM usage flat.
- **Post-Clip Reaction Buffer** - Add `+5s`, `+10s`, or `+15s` after pressing your save hotkey so you never cut off your friends' reactions.
- **Hook-Free Toast Overlay** - External layered-window overlay (no DLL injection or game hooks) with a corner countdown card, slide pill in Medal theme, a dedicated **Overlay** settings tab, and Windows notification fallback.
- **On-Demand Lossless Snipping Tool (`Ctrl+Shift+S`)** - Separate `rewind-snip.exe` sleeps at `0 MB` RAM when idle and opens a VSync Region, Window, or Display overlay with instant lossless PNG + clipboard copy and optional auto-save to `Pictures\Rewind` (can replace `Win+Shift+S`).
- **Voice Clip Trigger** — Optional offline keyword spotter (`"Rewind, clip that"`) to save instant replays hands-free, with adaptive noise-floor detection, speech gain, and accent-tolerant matching.
- **Auto Clipping (Alpha)** — Optional event-driven auto clipping via local audio excitement spikes, Valve GSI (CS2 / Dota 2), Riot Live Client API (League of Legends), and game log watchers (Rocket League / Minecraft), with dedicated **Settings → Auto Clip** controls, top-bar status indicator, and strict anticheat-safe read-only boundaries.
- **Hook-Free Game Detection** — Detects active games via foreground window titles, classes, and process names (`SetWinEventHook`) only. Never opens game process handles for memory reads, injects overlay DLLs, or hooks DirectX. Includes a **Running apps** dropdown picker (with UWP support) for Recognized/Ignored lists, game-only window capture in `Auto` / `Auto-Switch to Game` (clearing pre-switch Desktop buffers), and full-monitor `Desktop` capture with multi-monitor selection.

### Audio, Editing & Sharing
- **Mixed Audio + Opt-In Multi-Track Stems** — Captures WASAPI system loopback and microphone into a single mixed track (`Rewind Mix`) by default for consistent playback across Discord and players, with opt-in separate stems in **Settings → Audio**, independent volume sliders, and global mic-mute hotkey (`Ctrl+M`).
- **1-Click Export Presets (Discord `< 20 MB`, Custom Cap, H.264 & Lossless)** — Split export pill in the clip player runs your last-used preset in one click: **Discord `< 20 MB`**, **Custom Size Cap (`5–500 MB`)**, **H.264 Compatible**, or **Original Quality** (lossless remux), with live resolution/FPS previews and automatic clipboard copy.
- **Lossless Quick Trim, Clip Editor & `9:16` Vertical** — Multi-threaded NV12 + OpenGL GPU YUV→RGB shader clip player (`120 fps`, display-paced VSync, plus `WGL_NV_DX_interop2` on same-adapter AMD), timeline hover previews, **Keep Original / Stretch 16:9** aspect toggle, next-clip advance on delete, playhead-snapping trim handles, progressive streaming filmstrip thumbnails, instant lossless IDR-keyframe MP4/MKV trimming (non-blocking so live replay keeps recording), an opt-in **Clip Editor** (**Settings → Clipping**) with aligned `Clip` + multi-track audio waveforms (`Game Audio`, `Voice`, `Music`, `Microphone`) to split/cut/mute segments, and `9:16` vertical export.

### Library, Design & Zero Bloat
- **Split Tray Daemon + Ephemeral UI** - Pure Rust + `egui` with no Electron, Chromium, Overwolf, or bundled `ffmpeg.exe`. Closing the window exits the UI completely (`0 MB` UI RAM) while the tray daemon stays active.
- **No Admin Rights or UAC** - The daemon, UI, Snipping Tool, installer, and per-user "Start with Windows" entry all run at normal user integrity. Windows blocks global hotkeys while an elevated (administrator) game window has focus.
- **SQLite Clip Library & Bulk Actions** — Auto-generated thumbnails, per-game folders, search, sorting, favorites, collections, multi-select bulk actions (export to folder, favorite, delete), an 8-second **Undo Delete** (sends purged clips to the Windows Recycle Bin), and **Unlimited** storage by default (with optional `50–500 GB` auto-cleanup cap).
- **Custom Looks, Themes, Game Covers, Hotkeys & Discord RPC** — Switch between **Rewind** and **Medal** UI themes, set a custom wallpaper image or looping video with blur/brightness and auto-extracted accent colors, upload custom `Your Games` covers or pull official SteamGridDB game covers + icons, bind layout-independent Win32 hotkeys (including **Add Bookmark**, **Toggle Instant Replay**, international layouts, Numpad, media keys) with optional custom keybind sounds, switch UI language (**English**, **Deutsch**, **Greek**), show the running game's cover plus a Rewind badge on Discord Rich Presence (needs a free SteamGridDB API key in **Settings → Personalization**), and update in one click from GitHub Releases.

## How Rewind Compares

| Feature | Rewind | Medal / Outplayed | ShadowPlay / ReLive | OBS Studio |
| :--- | :---: | :---: | :---: | :---: |
| **100% Local, Free & Open Source** | ✅ GPL-3.0 | ❌ Ads / Paywalls | ❌ Proprietary | ✅ GPL-2.0 |
| **Any GPU (`NVENC` / `AMF` / `QSV`)** | ✅ | ✅ | ❌ Vendor-locked | ✅ |
| **Zero-Copy GPU Capture Pipeline** | ✅ `D3D11` → `MFT` | ⚠️ | ✅ | ✅ |
| **Audio Tracks (Game + Mic)** | ✅ Mix + opt-in stems | ⚠️ | ✅ | ✅ |
| **No Electron / Overwolf Bloat** | ✅ Native Rust | ❌ | ✅ | ✅ |
| **RAM Ring Buffer + Manual Recording** | ✅ | ⚠️ Disk-only | ✅ | ✅ |
| **1-Click Discord `< 20 MB` Export** | ✅ | ❌ Paid / Cloud | ❌ | ❌ |
| **Built-in Library & Lossless Trim** | ✅ | ✅ | ⚠️ Basic | ❌ |
| **No DLL / Overlay Injection** | ✅ | ❌ | ⚠️ Overlay | ⚠️ Game Capture |

## Install

1. Download **`Rewind-Setup-x64.exe`** from [Releases](https://github.com/BioBuch/Rewind/releases/latest).
2. Run the installer and click **Install**.
3. Answer the quick first-run setup questions and follow the short interactive tour.

> [!NOTE]
> No administrator rights are required to install, update, or enable **Start with Windows** — there is no UAC prompt.
>
> Windows SmartScreen may show an unknown-publisher warning on `Rewind-Setup-x64.exe` because the release binary is not yet code-signed. Binaries are unsigned and updates are verified by SHA-256 digest only.

**Requirements:** Windows 11 (x64) and a DirectX 11 GPU with hardware video encoding (`NVIDIA`, `AMD`, or `Intel`).

## Build from Source

Requires Rust (MSVC toolchain) and Windows SDK build tools:

```powershell
git clone https://github.com/BioBuch/Rewind.git
cd Rewind
cargo build --release --bin rewind --bin rewind-daemon --bin rewind-snip
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item target/release/rewind.exe dist/rewind.exe -Force
Copy-Item target/release/rewind-daemon.exe dist/rewind-daemon.exe -Force
Copy-Item target/release/rewind-snip.exe dist/rewind-snip.exe -Force
cargo build --release --bin Rewind-Setup
```

Run tests with:

```powershell
cargo test --workspace
```

## Code Signing Policy

Free code signing is provided by [SignPath.io](https://signpath.io), using a certificate by the [SignPath Foundation](https://signpath.org).

- **Committers and Reviewers:** [BioBuch](https://github.com/BioBuch)
- **Approvers:** [BioBuch](https://github.com/BioBuch)
- **Build Provenance:** Official release binaries (`rewind.exe`, `rewind-daemon.exe`, `rewind-snip.exe`, `Rewind-Setup-x64.exe`) are built exclusively on GitHub-hosted Actions runners (`windows-latest`) directly from this repository.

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
