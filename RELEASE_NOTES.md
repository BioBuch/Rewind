# ⏪ Rewind v1.3.1

## ✨ What's New
- ✂️ **Clip Editor (Opt-In in Settings)**: Added a **Clip Editor** toggle under **Settings → Clipping** (default: **Off**). When enabled, replaces the modal **Favorite** button with **Edit** (Favorite stays on card hover and right-click menus):
  - **Split & Cut**: Split clips at the playhead into separate segments on a time ruler and delete unwanted segments losslessly.
  - **Per-Track Audio Mute & Waveforms**: View separate **Game Audio** and **Mic** tracks with live waveforms, mute whole tracks, or mute individual segments (on either the `Clip` or audio tracks).
  - **Save as Copy / Overwrite Original**: Save edited clips as a new copy (`(Edited)`) or overwrite the original in place, with an unsaved-edits confirmation prompt and smooth iOS-style transitions + 60fps+ playhead scrubbing.
- ⚡ **120fps & Concurrent Streaming Performance**: Tuned hardware capture pacing, GPU thread priority, vendor-matched MFT selection (`Auto`), and CQP `QualityVsSpeed` preset so Rewind stays smooth alongside 60fps Discord Source streams.
- 🎨 **Higher Video & Audio Quality**: Tightened CQP P-frame QP (`qp + 1`) for crisper motion and bumped saved AAC audio from `128 kbps` to `192 kbps`.

## 🛠️ Bug Fixes & Safety
- 🗑️ **Recycle Bin Deletion**: Deleted clips are now sent to the Windows Recycle Bin instead of permanent deletion.
- 🔊 **Separate Audio Track Isolation**: Fixed MP4 muxing and MediaFoundation playback order so **Game Audio** and **Mic** stay cleanly isolated on separate tracks.
- 🎮 **Discord Rich Presence**: Fixed `"{Game} With Rewind"` activity display and idle state when games close.

## 📦 Installation & Checksums
Download and run **`Rewind-Setup-x64.exe`** below to update automatically. 🚀

- **Local `Rewind-Setup.exe` MD5**: `6CDDA630CAAED1969E9AF20C8EBF99FC`
- **CI Build Checksums**: See attached `Rewind-Setup-x64.exe.md5` and `Rewind-Setup-x64.exe.sha256`
