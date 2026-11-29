# ⏪ Rewind v1.2.1

## ✨ What's New
- ⌨️ **Full Keyboard Keybind Support**: Rebind hotkeys to `F13`–`F24`, `Tab`, `Enter`, `Backspace`, `Insert`, `Delete`, `Home`, `End`, `PageUp`, `PageDown`, Arrow keys (`Up`/`Down`/`Left`/`Right`), and punctuation (`-`, `=`, `[`, `]`, `\`, `;`, `'`, `,`, `.`, `/`, `` ` ``) — plus `Esc` to unbind (`None`).
- 📋 **Audio Diagnostics Log**: Added persistent WASAPI logging to `audio_diag.log` (endpoints, `GetMixFormat`, `Initialize` status, silent/peak stats, and saved clip track counts) with an **Open Audio Log** button in **Settings → Audio** to make troubleshooting audio issues instant.
- 🌐 **Website Updated**: Updated the Rewind landing page for `v1.2.1`.

## 🛠️ Bug Fixes
- 🔊 **Multi-Track Audio Playback (`Separate Audio Tracks`)**: Fixed Rewind's built-in player only decoding the first audio track when **Separate Audio Tracks** was enabled — now decodes and mixes all audio tracks cleanly during in-app playback.

## 📦 Installation & Checksums
Download and run **`Rewind-Setup-x64.exe`** below to update automatically. 🚀

- **Local `Rewind-Setup.exe` MD5**: `37C00CEE4F7701C6AC5E5ECD2576B31B`
- **CI Build Checksums**: See attached `Rewind-Setup-x64.exe.md5` and `Rewind-Setup-x64.exe.sha256`
