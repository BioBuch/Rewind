# Rewind v2.0.1

This release adds player bookmarks with automatic kill markers, auto-stops manual game recordings when the game closes, restores "Show in folder" to clip right-click menus, and fixes a wide set of audio, recording, capture, and multi-monitor bugs.

## New
- **Player bookmarks and kill markers**: detected kills (Valorant screen detection and Auto Clip kill events) appear automatically on the clip timeline and editor filmstrip in all three themes (Rewind, Rewind Refresh, and Medal). Press `B` or click the bookmark button in the player to add or remove manual bookmarks, left-click a marker to jump to it, and right-click to remove it. Trims, cuts, and speed changes keep markers aligned.
- **Auto-stop manual recordings on game exit**: when you record a game manually, Rewind stops and saves the recording 8 seconds after the game window and process close without switching to Desktop. Alt-Tabbing or minimizing does not stop it, and manual Desktop recordings stay manual.

## Changed
- **Show in folder restored**: "Show in folder" is back in the clip right-click menu across Rewind, Rewind Refresh, and Medal (with translated labels in English, German, and Greek).
- **Player-only bookmarks**: removed the unused global Add Bookmark hotkey and sound rows from Settings while keeping old config files compatible.
- **Unmodified hotkeys while gaming**: single-key global hotkeys (like `F8`) now trigger even while Shift, Ctrl, or Alt are held in game.

## Fixed
- **Player scrubbing, seeking, and playhead sync**: scrubbing and seeking high-frame-rate HEVC clips no longer stall for ~1 second inside Media Foundation or trigger repeated catch-up freezes. Dragging previews keyframes smoothly on a dedicated low-latency reader, releasing lands on the exact frame before starting playback and audio, hover previews no longer block, and the playhead no longer pins behind or jumps to stale seek positions.
- **Long clips past 11:39**: decoded audio now spills to a self-deleting temporary file instead of stopping at 128 MB, so playback and edited saves keep audio to the end. Clips longer than 13.2 hours now write 64-bit MP4 durations.
- **Volume edits and audio safety**: volume changes now save on single-track clips and on every stem (including speed changes). Unreadable audio fails the save cleanly without overwriting the original, and Copy Video reports an error instead of copying the unedited file.
- **Short cuts between keyframes**: editor cuts inside a single keyframe interval keep the requested video using hidden lead-in frames instead of jumping forward.
- **Disk space during manual recording**: Rewind checks free disk space and spool writer errors every second, stopping and saving before the drive runs out instead of silently dropping packets.
- **Encoder overload recovery**: temporary encoder overload no longer locks Native resolution down for the rest of the session (retries full size after 10 minutes, never splits an active recording, and resets when Replay turns off).
- **Static windowed games**: paused or lobby windows reopen WGC instead of falling back to full-monitor Desktop capture.
- **Multi-monitor and DPI window restore**: Rewind restores its window size and position accurately on scaled and multi-monitor setups instead of pulling windows back to the primary display.
- **Game detection and Auto Clip**: UWP games unwrap `ApplicationFrameHost.exe` and respect custom/ignore rules; CS2 Auto Clip ignores spectated teammate kills while keeping own-team round wins; League of Legends matches Riot IDs with or without `#TAG`; log tailing handles non-UTF-8 and partial lines safely.
- **Reliability**: leftover recording recovery scans subfolders without duplicating parts, Mic and Auto Clip switches no longer race with `UpdateConfig`, clip renames never collide with existing files, Rewind stops modifying the user's `DisabledHotkeys` registry entry on startup, and updater/voice-model downloads use stall timeouts instead of a 180-second total cap.

## Good to know
- Windows may show a SmartScreen warning because Rewind is not signed yet.
- Clip hotkeys do not work while a game runs as administrator.

## Install
Download and run **`Rewind-Setup-x64.exe`**. For an unattended install, use `Rewind-Setup-x64.exe --silent`. Checksums are in the attached `.sha256` and `.md5` files.
