# Rewind v2.0.4

This update adds Push to Talk and mouse side-button hotkeys, Egyptian Arabic with right-to-left layout, Russian, rotated monitor capture, and fixes for mic crackling with noise suppression and black installer windows.

## New
- **Push to Talk**: switch between Open Mic and Push to Talk in Settings -> Audio (default key: Mouse 4). Keeps your mic stream open with a 200 ms release tail so words do not cut off, shows a live PTT indicator in Audio settings and the recorder menu, and warns if your key clashes with another hotkey.
- **Mouse 3, 4, and 5 hotkeys**: bind middle click and mouse side buttons to any hotkey via Windows Raw Input (only active when a mouse button is bound).
- **Egyptian Arabic with full RTL layout**: added `ar-EG` with right-to-left mirroring across all three themes while keeping the video player and timeline left to right. Translated by [Ash](https://github.com/pyes6855).
- **Russian**: added Russian across all three themes. Translated by [mousEHEHE](https://github.com/mousEHEHE).
- **Full app translation coverage**: overlays, tray menu, snipping toolbar, file dialogs, status messages, and previously hardcoded UI labels can now be translated. Community translation template added in `translations/en_template.txt`.

## Fixed
- **Upside-down and rotated monitors**: DXGI capture now rotates 90, 180, and 270 degree displays upright on the GPU with zero extra work on normal 0 degree monitors. Portrait screens record at proper portrait dimensions instead of squashing.
- **Mic crackling with noise suppression**: replaced the per-packet silent-channel check with a stateful channel mirror and 40 ms smooth crossfade, fixing crackling and distortion when using Equalizer APO or SteelSeries Sonar noise suppression on 2-channel audio interfaces and centering one-sided mics cleanly.
- **Black Rewind-Setup window**: the installer now uses DX12 with automatic OpenGL fallback and a startup crash guard, fixing solid black installer windows on affected GPU drivers.
- **UI and translation layout**: dynamic slider value widths, dropdown width measurement in the drawn font, Medal mic-mode button padding, and responsive Medal library game tabs so tabs never overlap `Filter by:` in narrow windows.
- **CI and security scans**: fixed Windows CI tests on machines without HEVC Video Extensions and cleared false-positive CodeQL alerts.

## Good to know
- Windows may show a SmartScreen warning because Rewind is unsigned.
- Keyboard and mouse hotkeys (including Push to Talk) do not fire while a game running as administrator is in front.
- Saving Arabic or Russian in v2.0.4 and downgrading to an older version resets `config.toml` to defaults because older versions do not know those languages.
- Set `REWIND_RENDERER=opengl` to force OpenGL if DX12 has driver issues.

## Install
Download and run **`Rewind-Setup-x64.exe`**. Silent install: `Rewind-Setup-x64.exe --silent`. Checksums are in `.sha256` and `.md5`.
