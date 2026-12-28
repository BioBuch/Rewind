# Rewind v2.0.5

This update adds French, cascading Quick Settings submenus, a "Just watched" clip highlight, adaptive frame-rate recovery for busy encoders, and fixes for AMD H.264 clips, long recordings losing audio on device switch, library scroll resets, and Windows Alt+Tab being detected as a game.

## New
- **French**: added French (`Français`) across all three themes. Translated by [Giuliano](https://github.com/giupyyy).
- **Cascading Quick Settings submenus**: Clip duration, Capture source, Quality, Microphone, and Audio now open cleanly to the side across all three themes with automatic edge-flip, diagonal hover corridor, full keyboard navigation, and RTL support.
- **"Just watched" clip highlight**: the last clip you opened stays dimmed with an accent-colored outline and a "Just watched" label in the library so you never lose your place.
- **Adaptive frame-rate control and recovery**: when the video encoder cannot keep up at 90 or 120 fps (for example while streaming on Discord), Rewind steps down gracefully (`90 -> 60 -> 45`, `120 -> 60`), automatically retries your chosen frame rate (15 s backing off up to 5 min) without changing your saved setting, and shows a clear banner with **Retry**, **Keep**, and **Dismiss** actions. Clicking **Keep** leaves active recordings and your replay buffer untouched.

## Fixed
- **AMD H.264 black clips, `(part N)` splits, and 90 fps speed**: capture now preserves the encoder's actual in-stream SPS/PPS headers instead of stale startup headers, eliminating corrupt black segments and false format-change splits, and uses a faster AMD H.264 quality preset so 60 and 90 fps keep up cleanly.
- **Long recordings losing audio on device switch**: WASAPI loopback and microphone capture now follow Windows default audio device switches within ~3 seconds instead of recording silence, and AAC encoding failures or truncated AAC output fall back cleanly to uncompressed PCM.
- **Clip library jumping back to the top**: backing out of a clip, switching tabs, filtering, or deleting clips now restores your exact scroll position and view state across all three themes and RTL.
- **Alt+Tab "Task Switching" recorded as a game**: Windows shell overlays (Alt+Tab, Start, Search, Lock screen, Snipping Tool, Game Bar, NVIDIA Overlay, Steam Big Picture) are no longer detected as games in any Windows language, and Alt+Tabbing keeps your active game captured steadily.
- **Encoder stall surface safety**: unified in-flight surface and timestamp tracking with sample-time matching prevents stalled encoders from recycling surfaces still in use, and automatically reopens an encoder that stops producing output for 5 seconds.

## Good to know
- Windows may show a SmartScreen warning because Rewind is unsigned.
- Saving French in v2.0.5 and downgrading to v2.0.4 or older resets `config.toml` to defaults because older versions do not know French (the same applies to Arabic and Russian before v2.0.4).
- Sample-time surface matching is verified on AMD hardware (11,983 / 11,983 outputs matched on RX 580X). If NVIDIA or Intel users ever see `"sent nothing for 5 s"` in `%APPDATA%\Rewind\rewind.log`, please report it on Discord or GitHub.
- On single-encoder GPUs, streaming on Discord or using Discord Clips shares the hardware video encoder; Rewind will step down automatically while the encoder is busy and return to your chosen frame rate once it is free.

## Install
Download and run **`Rewind-Setup-x64.exe`**. Silent install: `Rewind-Setup-x64.exe --silent`. Checksums are in `.sha256` and `.md5`.
