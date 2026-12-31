<div align="center">

<a href="https://biobuch.github.io/Rewind/">
  <img src="assets/icon_blue.png" alt="Rewind" width="88" />
</a>

<h1>Rewind</h1>

<p>Fast game clipper and instant replay tool for Windows 11, written in Rust.</p>

<p>
  <a href="https://github.com/BioBuch/Rewind/releases/latest"><img src="https://img.shields.io/github/v/release/BioBuch/Rewind?label=release&color=2563eb" alt="Latest release" /></a>
  <a href="https://github.com/BioBuch/Rewind/releases"><img src="https://img.shields.io/github/downloads/BioBuch/Rewind/total?label=downloads&color=1f2937" alt="Total downloads" /></a>
  <a href="https://biobuch.github.io/Rewind/"><img src="https://img.shields.io/badge/Website-biobuch.github.io-2563eb" alt="Website" /></a>
  <a href="https://discord.gg/HfXe7dwFXV"><img src="https://img.shields.io/badge/Discord-Join-5865F2?logo=discord&logoColor=white" alt="Discord" /></a>
  <a href="https://ko-fi.com/rewindapp"><img src="https://img.shields.io/badge/Ko--fi-Support-FF5E5B?logo=ko-fi&logoColor=white" alt="Ko-fi" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPLv3-1f2937" alt="License: GPL v3" /></a>
</p>

<p>
  <a href="https://apps.microsoft.com/detail/9PC3F4TT0Z71"><img src="docs/microsoft-store.svg" alt="Download from the Microsoft Store" height="44" /></a>
</p>

<p>
  <a href="https://biobuch.github.io/Rewind/">Website</a> &nbsp;·&nbsp;
  <a href="#install">Download</a> &nbsp;·&nbsp;
  <a href="#features">Features</a> &nbsp;·&nbsp;
  <a href="#memory-footprint">Benchmarks</a> &nbsp;·&nbsp;
  <a href="#how-rewind-compares">Compare</a> &nbsp;·&nbsp;
  <a href="#build-from-source">Build</a>
</p>

<br />

<img src="docs/screenshots/home.png" alt="Rewind Home and Highlights interface" width="100%" />

</div>

Rewind keeps a rolling hardware-encoded replay buffer in RAM and lets you toggle manual game or screen recording anytime. It saves synchronized MP4 or MKV clips locally with no account, telemetry, bundled `ffmpeg.exe`, overlay DLL injection, or game memory reading.

Rewind runs on **Windows 11 (x64)** with any **NVIDIA (NVENC)**, **AMD (AMF)**, or **Intel (QuickSync)** GPU. Everything runs under a normal user account with no administrator rights, kernel driver, or UAC prompt (Windows blocks global hotkeys while an elevated game window has focus). Release binaries are currently unsigned.

## Features

### Capture and recording

| Area | Details |
| :--- | :--- |
| Zero-copy GPU pipeline | Captures via Windows Graphics Capture (`WGC`) and DXGI Desktop Duplication with automatic alt-tab and minimize recovery. Frames stay on the GPU (`D3D11` to `Media Foundation`) with `OPTIMAL_QUALITY` color conversion, GPU HDR-to-SDR tone mapping, `Native` resolution, live-preview recording color controls (brightness, contrast, saturation, hue), optional GPU CAS sharpening (including at `Native` resolution, `Off` / `Light` / `Medium`), and `Off` / `Auto` / `On` Eco Mode. |
| Encoders and quality | Supports `HEVC`, `AV1`, and `H.264` hardware encoding on NVENC, AMF, and QuickSync up to `4K` at `120 fps` (or any rate from `15` to `240 fps`, with adaptive frame-rate step-down and automatic recovery when the encoder cannot keep up). Fresh installs on PCs without Microsoft's HEVC Video Extensions default to `H.264` so clips play immediately. |
| RAM ring buffer | Keeps `15 s` to `5 min` in RAM with an automatic budget (`48 MB` to `4 GB`, `270 MB` at the default 1080p60 HEVC 30 s setting) to avoid constant SSD writes. Optional `+5s`, `+10s`, or `+15s` post-clip reaction buffer captures reactions after you hit save. |
| Manual recording | Start or stop continuous game and screen recording from the top bar (`Rec`), global hotkey (`F10`), or tray menu. Packets spool straight to disk so long recordings keep RAM flat, and manual game recordings stop and save automatically 8 seconds after the game closes. |
| Hook-free game detection | Tracks active games through foreground window titles, classes, and process names (`SetWinEventHook`) only. Includes a Running apps picker (with UWP support) for Recognized and Ignored lists, Auto-Switch to Game (clearing pre-switch Desktop buffers), and full-monitor Desktop capture with multi-monitor selection. |
| Voice and auto clipping | Optional offline voice trigger (`"Rewind, clip that"`) with adaptive noise-floor detection, speech gain, and accent-tolerant matching. Optional Auto Clipping (Alpha) reads Valorant kills (16:9 and 4:3) and round score from already-recorded frames (no game memory reads), plus local audio excitement spikes, Valve GSI (CS2 and Dota 2), Riot Live Client API (League of Legends), game log watcher (Minecraft; Rocket League coming soon), and a Mark Kills Only mode that places markers without auto-saving separate clips. |

### Editing, audio, and export

- Single mixed audio track (`Rewind Mix`) by default from WASAPI system loopback and microphone (automatically following Windows default device switches), plus opt-in separate stems (`Game Audio`, `Voice`, `Music`, `Microphone`, and up to 4 custom isolated app tracks) in Settings -> Audio, independent volume sliders, Push to Talk (including Mouse 3/4/5), and global mic-mute (`Ctrl+M`).
- Built-in 120 fps GPU video player rendering on DirectX 12 (`wgpu`) with automatic OpenGL fallback (and CPU NV12 fallback if shaders fail), direct multi-threaded H.264/HEVC decoding with automatic GPU decode fallback on slow CPUs, event-driven WASAPI audio sync, player bookmarks (`B`) and automatic kill markers, smooth skip previews while playing, an Up Next clip strip, a fixed Details sidebar, click-to-rename titles, `0.5x` to `2x` clip speed (keeping normal voice pitch during playback, save, copy, and export), timeline hover previews, Keep Original or Stretch 16:9 toggle, and progressive filmstrip thumbnails.
- Built-in Clip Editor (enabled by default; toggleable in Settings -> Clipping & Storage) with playhead-snapping frame-exact lossless MP4/MKV trim, scrubbable timeline ruler and filmstrip, and scrollable aligned multi-track audio waveforms to split, cut, or mute segments while instant replay keeps recording. Saving an edited clip keeps manual bookmarks aligned and clears automatic kill markers.
- One-click split export button that remembers your last preset: Discord `< 20 MB`, Custom Size Cap (`5` to `500 MB`), H.264 Compatible, and Original Quality (lossless remux), with live resolution/FPS previews and automatic clipboard copy.

### Overlay, snipping, and library

- External layered-window toast overlay with zero DLL injection or game hooks, compact pill popups in the Rewind themes, slide pills in the Medal theme, Hotkeys & Overlay settings controls, and Windows notification fallback. Optional experimental keystrokes overlay can render pressed keys, mouse buttons, or Xbox / PlayStation (native DualShock 4 & DualSense USB/Bluetooth, no DS4Windows required) controller inputs into new recordings.
- Dedicated **Share Settings** page to copy compact `RWD1:` theme/settings codes (with 4 selectable toggles) and preview a pasted code before applying it.
- Optional upload to your own Google Drive with 1-button playable links, auto-upload that pauses while you play, verified auto-delete, and a choice to delete a clip from your PC, Google Drive, or both.
- Full controller support: browse and edit in the Rewind window with a gamepad, and bind button combos to save a clip, record, or open Rewind over your game. Controllers are only read, with no drivers or simulated input.
- Separate on-demand snipping tool (`rewind-snip.exe`) that stays at `0 MB` RAM until you press `Ctrl+Shift+S` (or enable `Win+Shift+S` replacement). Opens a VSync overlay where you hover to highlight a window or display, click to capture it, or drag a custom region, with instant lossless PNG clipboard copy and optional auto-save to `Pictures\Rewind`.
- Split native Rust tray daemon and ephemeral `egui` interface. Closing the window shuts down the UI process completely (`0 MB` UI RAM) while the daemon stays in the tray.
- SQLite clip library with per-game folders, auto-generated thumbnails, search, sorting, favorites, collections, bulk export/favorite/delete, an 8-second Undo Delete via the Windows Recycle Bin, and Unlimited storage by default (with an optional `50` to `500 GB` cap).
- Three built-in themes (Rewind with translucent glass cards over your background picture, Rewind Refresh, and Medal) with cascading Quick Settings side menus, library scroll position preservation, a "Just watched" clip highlight, 8 folding Settings pages, and jump-to-setting search. Set a custom wallpaper image or looping video with blur/brightness and auto-extracted accent colors, upload custom game covers or pull official SteamGridDB covers and icons, bind layout-independent Win32 hotkeys (Save Clip, optional Second Save Clip with its own length, Left/Right solo modifiers, Manual Recording, Toggle Instant Replay, Push to Talk, Mouse 3/4/5, international layouts, Numpad, media keys) with optional custom keybind sounds, switch UI language (English, Deutsch, Greek, Egyptian Arabic with RTL, Russian, French), display the running game on Discord Rich Presence (game icons work automatically via Discord and Steam; an optional free SteamGridDB API key in Settings -> Appearance adds wide game covers), and update in one click from GitHub Releases.

<p align="center">
  <img src="docs/screenshots/settings.png" alt="Rewind Settings and Info screen" width="55.5%" />
  <img src="docs/screenshots/editor.png" alt="Rewind Lossless Trim and Multi-Track Audio Stems" width="43%" />
</p>

## Memory footprint

Rewind separates background capture from the interface into two native Rust binaries. When the window is closed, only the tray daemon stays resident.

```text
Rewind (Measured, UI closed)   ████                 77.5 MB
NVIDIA ShadowPlay              ███████████          150 to 350 MB
Overwolf / Outplayed           ███████████████      200 to 500 MB  (500 to 1,000+ MB active)
AMD Adrenalin / ReLive         ████████████████     300 to 500 MB  (Instant Replay active)
Medal.tv (Electron)            ██████████████████   300 to 600 MB  (700 to 1,000 MB active)
SteelSeries GG / Moments       ██████████████████   300 to 600 MB  (600 to 1,200 MB active)
OBS Studio                     ████████████████████ 400 to 1,000+ MB
```

<sub>Rewind measured on AMD Ryzen 5 5600X and Radeon RX 580X, Windows 11 IoT Enterprise build 26200, 1080p60 HEVC, 30 s ring buffer full (`77.5 MB` working set, `83.2 MB` private, `1.10%` of one core; UI = `0 MB` when closed). Competitor figures are user-reported idle and background ranges and vary with buffer settings and plugins.</sub>

<details>
<summary>Measured benchmarks (v1.4.1) and release binaries (v2.1.0)</summary>

<br />

Measured on `AMD Ryzen 5 5600X` (12 threads), `AMD Radeon RX 580X` (8135 MB VRAM, AMD AMF), `15.9 GB RAM`, `Windows 11 build 26200`, `1920x1080 @ 185 Hz`:

| State | Working Set / Private | CPU | Notes |
| :--- | :--- | :--- | :--- |
| Idle, replay off, UI closed | `36.7 MB` / `12.7 MB` | - | `idle_off.csv` (cold start median: `10 ms` across 5 runs) |
| Idle, replay on (1080p60 HEVC) | `77.5 MB` / `83.2 MB` | `1.10%` of 1 core | `idle_replay.csv`, 30 s Desktop ring saturated |
| Recording 1080p60 | Not measured on this machine | Not measured | Dropped frames/min not measured here |
| UI open (library idle) / closed | `134.0 MB` / `195.1 MB` -> `0 MB` | `1.40%` of 1 core | `ui_playback.csv` (active playback not measured) |

- Ring buffer budget formula: `clip_mb * 3.00` (CQP) or `1.15` (CBR) + audio + `16 MB`, clamped to `48 MB` to `4 GB`, at default 1080p60 HEVC CQP 19.
- Encoder probe (`AMD Radeon RX 580X`): `282.0 MP/s` (`HEVC` and `H.264` supported, `AV1` unsupported; 1080p120 supported; 4K120 not verified on this machine).
- Release binaries (`v2.1.0`): built by GitHub Actions on release (`rewind.exe`, `rewind-daemon.exe`, `rewind-snip.exe`, `Rewind-Setup-x64.exe`).

</details>

## How Rewind compares

| Capability | Rewind | Medal / Outplayed | ShadowPlay / ReLive | OBS Studio |
| :--- | :---: | :---: | :---: | :---: |
| Local, free, and open source | GPL-3.0 | Ads / paywalls | Proprietary | GPL-2.0 |
| Hardware encoders | NVENC / AMF / QSV | NVENC / AMF / QSV | Vendor-locked | NVENC / AMF / QSV |
| Zero-copy GPU pipeline | Yes (`D3D11` to `MFT`) | Partial | Yes | Yes |
| Audio tracks (game + mic) | Mix + opt-in stems | Partial | Yes | Yes |
| Native runtime (no Electron/Overwolf) | Rust + `egui` | No | Yes | Yes |
| RAM ring buffer + manual recording | Both | Disk-only | Both | Both |
| 1-click Discord `< 20 MB` export | Yes | Paid / cloud | No | No |
| Built-in library and lossless trim | Yes | Yes | Basic | No |
| Hook-free (no DLL or overlay injection) | Yes | No | Overlay | Game Capture hook |

## Install

Get Rewind from the [Microsoft Store](https://apps.microsoft.com/detail/9PC3F4TT0Z71), or use the installer from GitHub:

1. Download [Rewind-Setup-x64.exe](https://github.com/BioBuch/Rewind/releases/latest/download/Rewind-Setup-x64.exe) from the [latest release](https://github.com/BioBuch/Rewind/releases/latest).
2. Run the installer and click **Install**.
3. Finish the first-run setup and short interactive tour.

> [!NOTE]
> Installing, updating, and enabling **Start with Windows** do not require administrator rights or a UAC prompt.
>
> Windows SmartScreen may show an unknown-publisher warning on `Rewind-Setup-x64.exe` because release binaries are not yet code-signed. In-app updates are verified by SHA-256 digest.
>
> Switching from the Microsoft Store version to the desktop version? Install and open the desktop version once before uninstalling the Store version, so your settings, favorites, and clip list move over automatically.

## Build from source

Requires the Rust MSVC toolchain and Windows SDK build tools:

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

Run the test suite:

```powershell
cargo test --workspace
```

## Code signing policy

Free code signing is provided by [SignPath.io](https://signpath.io), using a certificate by the [SignPath Foundation](https://signpath.org).

- Committers and reviewers: [BioBuch](https://github.com/BioBuch)
- Approvers: [BioBuch](https://github.com/BioBuch)
- Build provenance: Official release binaries (`rewind.exe`, `rewind-daemon.exe`, `rewind-snip.exe`, `Rewind-Setup-x64.exe`) are built on GitHub-hosted Actions runners (`windows-latest`) directly from this repository.

## Disclaimer

Rewind captures the display using standard Windows APIs (`WGC` and `DXGI Desktop Duplication`) and does not read game memory, inject DLLs, or hook DirectX. Because third-party kernel anti-cheats (such as Riot Vanguard or Easy Anti-Cheat) operate at their own discretion and release binaries are currently unsigned, use Rewind at your own risk. Rewind and its contributors are not responsible for any game or account bans.

> [!TIP]
> In games protected by Riot Vanguard or BattlEye, switch to **Borderless Windowed** mode if Exclusive Fullscreen records a black screen.

All product names, logos, and brands are property of their respective owners.

## AI assistance

AI coding tools were used to assist with development. All AI-assisted code and changes are reviewed and verified by a human ([BioBuch](https://github.com/BioBuch)) before being added to the repository.

## Credits, support, and license

- Created by [BioBuch](https://github.com/BioBuch). New UI design and website by [Louss](https://www.instagram.com/louss.work). Special thanks to [redivonaut](https://github.com/redivonaut) for contributing. Egyptian Arabic translation by [Ash](https://github.com/pyes6855). Russian translation by [mousEHEHE](https://github.com/mousEHEHE). French translation by [Giuliano](https://github.com/giupyyy).
- Support development on [Ko-fi](https://ko-fi.com/rewindapp) or join the community on [Discord](https://discord.gg/HfXe7dwFXV).
- Licensed under the [GNU General Public License v3.0](LICENSE).
