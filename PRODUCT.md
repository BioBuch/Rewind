# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

Windows 11 PC gamers who clip gameplay in the background while playing competitive or casual games (including fullscreen, borderless, and windowed games) and share clips with friends on Discord without accounts, cloud uploads, or background bloat.

## Product Purpose

Rewind is a local-only, open-source (GPL-3.0) instant-replay clipper and recorder written in Rust. It keeps a rolling RAM ring buffer on the GPU with minimal overhead, lets users save instant replays or record manually, trim clips losslessly, edit audio/segments, and export clips strictly under Discord's 20 MB limit in one click.

## Positioning

Local-only zero-account alternative to ShadowPlay and Medal: zero-copy D3D11/WGC/DXGI GPU capture, native Win32/egui desktop app (`rewind.exe` + `rewind-daemon.exe`), built-in lossless IDR-keyframe trim + `< 20 MB` Discord compressor, and full user ownership of every MP4 on disk.

## Operating Context

- **Landing page (`docs/index.html`)**: Static GitHub Pages marketing & download site (`Persuade` mode) with live GitHub Releases version check, interactive screenshot tabs, feature grid, comparison table, and direct `Rewind-Setup-x64.exe` download.
- **Desktop app (`src/ui.rs`)**: Native Windows 11 `eframe`/`egui` app (`Operate` mode) paired with a headless background capture daemon (`rewind-daemon.exe`) over named pipes. Supports English, Deutsch, and Greek, custom wallpapers/accents, SteamGridDB covers, Discord Rich Presence, and Voice Trigger.

## Capabilities and Constraints

- Zero-copy GPU capture (`NVENC`, `AMF`, `QuickSync`) in `HEVC`, `AV1`, or `H.264` up to 4K 120 fps.
- Ephemeral UI process (`rewind.exe`) closes cleanly while `rewind-daemon.exe` keeps recording in the tray.
- No telemetry, no accounts, no cloud storage, no paid tiers.
- Unsigned binaries (Windows SmartScreen prompt expected until SignPath code-signing is active).

## Brand Commitments

- Name: **Rewind** (`Rewind Clipper` in SEO/web copy).
- Tone: Direct, technical, no-nonsense, gamer-focused, honest about constraints.
- Assets: App icon (`icon.png`, `favicon.ico`), product screenshots (`docs/screenshots/*.png`), GitHub Releases (`BioBuch/Rewind`), Discord community (`https://discord.gg/HfXe7dwFXV`).

## Evidence on Hand

- Measured performance stats in `README.md` and `docs/index.html` (RAM, CPU, GPU idle/capture metrics).
- Real product screenshots in `docs/screenshots/`.
- Open-source GPL-3.0 repository at `https://github.com/BioBuch/Rewind`.

## Product Principles

1. **Zero bloat, local first**: Everything runs locally on the user's GPU/RAM/disk with zero accounts or cloud lock-in.
2. **Instant sharing**: Lossless Quick Trim and 1-click `< 20 MB` Discord export make clipping-to-posting effortless.
3. **Never interrupt gameplay**: Background daemon stays lightweight, handles alt-tab/fullscreen/window transitions cleanly, and gets out of the way.
4. **Honest transparency**: State hardware limits, SmartScreen expectations, and codec support plainly.
