# Rewind v1.5.0

## What's New

### Highlights
- **1:1 Color Accuracy Across All GPUs**: Fixed D3D11 VideoProcessor `Nominal_Range` bitfield (`0–255` vs `16–235`), matched MFT input/output range on fallback, and enabled BT.709 color tags for AMD AMF alongside NVIDIA NVENC and Intel QuickSync — zero performance overhead.
- **4-Step Beginner Onboarding & Quick Tour**: Rebuilt first-run setup with GPU/Mic status, 4 capture presets (`Lite`, `Balanced`, `High`, `Max`), Hotkey presets (`Rewind`, `ShadowPlay`, `Medal`), Personalization, external clip import, and `Start Quick Tour`.
- **Running Apps Picker in Game Detection**: Added a `Running apps` dropdown (with window title, `.exe`, UWP child PID resolution, and `Active` / `In Recognized` / `In Ignored` status) to both Recognized and Ignored lists, plus `.exe` process-name matching.
- **Unlimited Storage by Default**: Set **Maximum Storage Limit** default to **Unlimited** (`∞` at the right end of the slider) and smoothly faded out the sidebar storage ring when Unlimited is active.

### Smoothness, Capture & Playback Fixes
- **First-Press `F8` Hotkey & Stuck Modifiers**: Fixed `dispatch_hotkey_action` dropping the very first hotkey press and reconciled `RawKeyState` modifiers against `GetAsyncKeyState` so UAC / `Win+L` never leaves hotkeys stuck.
- **Full `2:05` / `2:15` Post-Buffer Clips**: Sized ring-buffer window using `clip_length + clip_post_buffer_secs` so `+5s`/`+10s`/`+15s` reactions are never truncated.
- **Recording & A/V Sync**: Cleaned up orphaned `.recording_*.spool` files on daemon startup, fixed A/V desync on frame-0 drops and `>2s` frame gaps, and fixed `mix_pcm_layers` volume attenuation when extra stems are quiet.
- **UI & Clip Editor**: Offloaded immediate saves, folder moves, and wallpaper/avatar decode+blur off lock/UI paths; added `settings_row` dynamic width + `32px` icon/text leveling; allowed selecting any resolution/FPS with automatic budget adjustment; fixed Quick Trim playhead snap, split muted segment unmuting, `Reset` clearing track volumes/solo, and `Escape` / context-menu handling.
- **Hardening & Stability**: Fixed manual-reset `OVERLAPPED` pipe events, fresh-boot `Instant` subtraction underflows, WASAPI COM `Drop` order + `NaN` resampler guard, `game_icons` `@` host validation, NV12 padded-plane UV offset, and `on_exit` pending config flush.

## Installation & Verification
- Download and run **`Rewind-Setup-x64.exe`** below to install or update (or `Rewind-Setup-x64.exe --silent` for unattended install).
- **Note**: Binaries are unsigned (Windows SmartScreen prompt expected) and in-app updates are verified by SHA-256 digest only.
- **Checksums**: See attached `Rewind-Setup-x64.exe.sha256` and `Rewind-Setup-x64.exe.md5`.
