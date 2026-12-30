# Rewind v2.0.8

Custom frame rates from 15 to 240 fps, higher-quality CQP down to 10, per-codec GPU speed checks with honest Settings guidance, faster recovery after GPU dropouts, and lower UI overhead on high-refresh-rate monitors.

## What's New
- **Custom frame rate (15–240 fps)**: pick **Custom...** in the Frame Rate dropdown across all three themes (`Rewind`, `Refresh`, `Medal`) or Quick Settings. Automatically caps to the captured display's refresh rate (normalizing 59/119/143/164/179/239 Hz) and keeps backwards-compatible `config.toml` presets.
- **CQP quality down to 10**: removed the hidden internal QP floor of 12, fixed `CODECAPI_AVEncVideoEncodeQP` bit packing with `VT_UI8` scalar fallback and readback, updated file-size and RAM ring-buffer estimates up to 240 Mbps, and extended the CQP slider to **10–28** with an amber size/memory notice below 14.
- **Per-codec GPU speed check & clear Settings notices**: Rewind now measures H.264, HEVC, and AV1 encoder speeds separately up to 240+ fps with an honest 20% headroom reserve above 120 fps. Settings no longer silently drops your resolution when you pick a high frame rate; instead it shows an inline GPU limit notice with a one-click **Use N fps** button (and a **Match N Hz** button if a saved config exceeds your display).

## Performance & Reliability
- **Faster GPU dropout recovery**: if a display or GPU reset drops hardware encoding, Rewind now drops the no-encoder pipeline and retries with backoff (2 s to 64 s) instead of staying silent for up to 5 minutes.
- **Smoother overload step-down**: frame rates above 144 fps now step down through **144 fps** before dropping to 120 fps and 60 fps.
- **Lower UI CPU/GPU usage at 165–240 Hz**: background video repaints are paced to 12 fps (`83 ms`) instead of display refresh rate, redundant hover-preview repaints were removed, filtered/sorted clip lists are cached across frames, and Win32 window geometry is only queried on move or resize.

## Good to know
- On the first start after updating, Rewind runs a one-time per-codec encoder speed check before capture opens (a few seconds delay on that first launch; cancels cleanly if a game or recording starts).
- New Settings notice strings are translated into German and Greek; Arabic, Russian, and French fall back to English until translators fill them in.
- Windows may show a SmartScreen warning because Rewind is unsigned.

## Install
Download and run **`Rewind-Setup-x64.exe`**. Silent install: `Rewind-Setup-x64.exe --silent`. Checksums are in `.sha256` and `.md5`.
