# Rewind v1.4.1

## What's New
- **Discord Rich Presence**: Shows the detected game's square cover as the large image with the Rewind badge overlapping it, and displays `"<Game> with Rewind"` in the member list and profile header with `"Clipping <Game>"` and `"with Rewind"` beneath. Game art requires a free SteamGridDB API key (**Settings → Personalization**).
- **Single Mixed Audio Track by Default**: Clips now default to a single mixed `"Rewind Mix"` audio track (`1/sqrt(n)` headroom) for consistent playback in Discord and media players; separate stems are opt-in in **Settings → Audio** (existing configs migrate to off).
- **Show in Folder**: Added **Show in folder** to the clip right-click menu, a hover folder icon on clip cards, and a folder button in the clip player/editor header (with long-path support and missing-file toast).
- **Save & Replace on Trim**: Added **Save & Replace** alongside **Save as Copy** / **Save Trim** in both compact and expanded trim bars, with a confirmation prompt, safe `.bak` swap, player unlock, and automatic thumbnail refresh.
- **Compact Empty-Library Strip & Clean Startup**: Replaced the centered 480 px empty-library card with a compact inline strip, added a daemon-connecting overlay with stalled-engine feedback, always launch on the Home tab, and prevented maximized window dimensions from overwriting the saved window size.

## Installation & Verification
- Download and run **`Rewind-Setup-x64.exe`** below to install or update.
- **Note**: Binaries are unsigned (Windows SmartScreen prompt expected) and in-app updates are verified by SHA-256 digest only.
- **Checksums**: See attached `Rewind-Setup-x64.exe.sha256` and `Rewind-Setup-x64.exe.md5`.
