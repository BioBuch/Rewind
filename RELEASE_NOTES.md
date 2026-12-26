# Rewind v2.0.2

This release moves the app and video player to DirectX 12 with automatic OpenGL fallback, rebuilds playback around WASAPI audio sync, fixes striped clips on non-16-aligned screens, turns the Clip Editor on by default with a clearer timeline, and tightens Valorant kill detection.

## New
- **DirectX 12 display mode with OpenGL fallback**: Rewind now renders its UI and NV12 video on DirectX 12 (`wgpu`), falling back to OpenGL if DX12 fails to start, crashes twice in a row on startup, or loses the graphics device. UI thread priority is raised slightly for smoother playback while a game runs in the background, and dual-GPU laptops prefer the primary display adapter.
- **Rebuilt playback engine**: replaced `waveOut` and the old reader path with an event-driven WASAPI audio clock, an MP4 packet index that respects edit lists, and direct multi-threaded H.264/HEVC decoding. Audio sync stays tight across speeds, high-frame-rate HEVC holds up at `2x` on capable CPUs, and clicking in a playing clip shows decoded frames along the way instead of freezing on a keyframe while decoding to the target.
- **GPU decode fallback on slow CPUs**: if the CPU falls behind during normal-speed HEVC playback, decoding switches once to the graphics card and returns to the CPU if the card fails or lags.

## Changed
- **Clip Editor enabled by default**: new and upgraded installs show the Clip Editor by default (turning it off in Settings -> Clipping & Storage persists across restarts).
- **Clearer editor timeline**: in Rewind and Rewind Refresh, the video progress bar stays visible in the editor, the ruler has a track, ticks, playhead cap, and hover time pill, and clicking or dragging the filmstrip scrubs directly.
- **Kill markers cleared on edited saves**: saving an edited clip (`Save & Replace`, `Save as Copy`, or `9:16`) removes automatic red kill markers while keeping manual bookmarks aligned.
- **Eco Mode in Medal theme**: opening a clip skips rendering the library behind the player.

## Fixed
- **Striped clips on 1366x768 and similar screens**: fixed a stride mismatch on H.264 clips whose width is not a multiple of 16 (`1366x768`, `768p`, `740p`, `692p`). Old striped thumbnails regenerate automatically on startup without risking your clip database if the disk is full or locked. Original recordings are unaffected; Discord, size-limit, and H.264 exports made in v2.0.0 or v2.0.1 need to be re-exported.
- **Valorant kill detection**: switched to a faster scanline band detector with a wall filter and longer occlusion window so yellow walls, archways, and brief menus (like Escape) stop double-counting kills.
- **60 Hz screens and idle CPU**: 120 fps clips no longer stutter unevenly on 60 Hz displays while focused, and paused clip windows stop repainting when idle.
- **Editor mouse input**: middle-clicking or right-clicking timelines and trim handles no longer freezes playback or shifts trims, clicking a trim handle no longer cuts the clip, fast drags keep the release spot, and shaky clicks seek once.
- **Color range and compatibility**: full-range clips render accurate blacks and brights, OpenGL shaders support older GLSL versions with a CPU NV12 fallback, missing Windows decoders show a plain message (with an HEVC Video Extensions hint for HEVC), and failing audio devices back off instead of looping.

## Good to know
- Windows may show a SmartScreen warning because Rewind is not signed yet.
- Clip hotkeys do not work while a game runs as administrator.
- If DX12 causes display issues on your driver, set the environment variable `REWIND_RENDERER=opengl` to force OpenGL.

## Install
Download and run **`Rewind-Setup-x64.exe`**. Silent install: `Rewind-Setup-x64.exe --silent`. Checksums are in `.sha256` and `.md5`.
