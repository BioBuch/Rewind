# Rewind v2.0.3

This update adds custom isolated audio tracks, frame-exact lossless trim starts, 90 fps with steady frame pacing, safer Clean Install and Uninstall, H.264 defaults on PCs without Microsoft's HEVC extension, and fixes for Auto app-size flickering and 4:3 Valorant kills.

## New
- **Custom audio tracks**: add up to 4 extra isolated app tracks in Settings -> Audio (with inline rename, app picker, volume, toggle, and duplicate-app warning). All tracks appear in the clip editor and MP4 stems (MKV keeps them in Rewind Mix). Each active extra track uses about 11 MB of RAM per minute of replay.
- **90 fps and steady frame rate fallback**: added 90 fps. If an encoder falls behind, Rewind holds a steady half rate instead of bouncing up and down, and shows quick actions to lower FPS or switch codec.
- **Mark kills only**: new toggle in Settings -> Auto Clip adds kill markers to clips and manual recordings without auto-saving separate clips.
- **Allow overlapping clips**: new toggle in Settings -> Clipping & Storage lets back-to-back clips include footage from the previous clip.
- **Copy Problem Report**: button in Settings -> System copies a diagnostic summary (hardware, settings, renderer, recent warnings) with paths, usernames, clip names, and API keys removed.

## Changed
- **Safer Clean Install and Uninstall**: keeps your clips in `Videos\Rewind`, custom clip folders, exports (`exports` and `discord_exports`), and screenshots. Only Rewind's own app files, settings, logs, caches, and database are removed, and the installer waits up to 30 seconds for active saves before stopping the daemon.
- **H.264 default without HEVC Video Extensions**: fresh installs and exports default to H.264 (720p60 for Discord 20 MB) on PCs without Microsoft's HEVC decoder. Picking HEVC without a decoder shows a one-click switch to H.264.
- **Frame-exact lossless trim starts**: MP4 trims start on the exact frame where you drop the handle instead of snapping to an earlier keyframe, while staying lossless.
- **1-second keyframes above 60 fps**: recordings above 60 fps place a keyframe every second for faster exact seeking on 120 fps clips (60 fps and below stay at 2 seconds).

## Fixed
- **App Size Auto flickering and 4K windows**: fixed Auto size looping between 100%, 125%, and 150% on 1440p (100%) and 4K (150%) screens. 4K at 100% opens wider on first launch, and Auto zoom caps itself in narrow windows so the search bar does not cover Settings.
- **4:3 Valorant kill detection**: fixed the kill-feed crop offset on 4:3 stretched displays.
- **H.264 120 fps probe persistence**: saved results from the H.264 120 fps encoder test are no longer dropped on startup.
- **Medal clip editor layout**: audio tracks now scroll past 3, track names show full-name tooltips across all themes, and the time range and Reset wrap cleanly at 960 px instead of overlapping Mute Segment.
- **Imported MKV clips and duplicate keyframes**: fixed remuxing of imported MKV clips with small frames and prevented back-to-back duplicate keyframes.

## Good to know
- Windows may show a SmartScreen warning because Rewind is unsigned.
- Clip hotkeys do not work while a game runs as administrator.
- Saving `90 fps` in v2.0.3 and downgrading to v2.0.2 resets `config.toml` to defaults because v2.0.2 does not support 90 fps.
- Set `REWIND_RENDERER=opengl` to force OpenGL if DX12 has driver issues.

## Install
Download and run **`Rewind-Setup-x64.exe`**. Silent install: `Rewind-Setup-x64.exe --silent`. Checksums are in `.sha256` and `.md5`.
