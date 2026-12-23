# Rewind v1.7.2

Rewind v1.7.2 fixes H.264/Discord export frame drops, the built-in player green edge line, AMD RX 7900 XTX capture issues, phantom clip triggers, and F8 hotkey latency. It also adds a hook-free toast overlay, an on-demand lossless snipping tool, custom keybind sounds, and major RAM reductions across all binaries.

## Bug Fixes
- **Discord / H.264 Export Frame Drops**: Removed `IMFSample` buffer reuse (`reused_out_sample`) and `MF_SINK_WRITER_DISABLE_THROTTLING` during offline transcoding so async hardware encoders (such as RTX 40-series NVENC) pace cleanly without dropping or smearing frames between keyframes.
- **Built-in Player Green Line**: Applied `MF_MT_MINIMUM_DISPLAY_APERTURE` `(crop_x, crop_y)` offsets and `GL_LINEAR` half-texel UV clamping in the OpenGL NV12 shader (`paint_nv12_frame`) and CPU/D3D11 decoders so padded clips (such as `1440x1080` in `1088`) play cleanly without a green edge line.
- **AMD Radeon RX 7900 XTX + Ryzen Capture Fix**: Updated multi-GPU `MFTEnumEx` candidate negotiation so discrete Radeon AMF MFTs are tried when an iGPU MFT fails, synced `full_range` on fallback media types, and gated `temp_pipe` fallback on IDR keyframe presence (`has_video_idr`).
- **Phantom Clipping & Instant F8 Latency**: Filtered `VK__none_` (`255`) raw-input packets, added `ClipTriggerSource` live config gating with a 1.75s non-manual cooldown, fired validated clip feedback before background muxing, and fixed `Local\RewindClipUpdated` so new clips appear immediately in the library.

## New Features
- **Hook-Free Animated Overlay (Anticheat-Safe)**: External `UpdateLayeredWindow` SDF toast with 0% idle CPU, 0 MB VRAM, `WDA_EXCLUDEFROMCAPTURE`, a dedicated **Overlay** Settings tab, a live countdown bar on the Rewind corner card, a top-down slide pill in Medal theme, and a Windows Notifications fallback.
- **On-Demand Lossless Snipping Tool (`rewind-snip.exe`)**: Uses 0 MB RAM when idle and ~5 MB when open, with VSync dirty-rect `DwmFlush` selection, Region/Window/Display modes, instant lossless `PNG` + `CF_DIB` clipboard copy and `Pictures\Rewind` auto-save on release, `Ctrl+Shift+S` bind, and optional `Win+Shift+S` replacement.
- **Custom Keybind Sounds**: Opt-in per-hotkey audio files and independent volume sliders plus master volume in Settings -> Audio.
- **RAM Optimization & UI Polish**: Lazy audio mix buffers, reused encoder packet vectors, lean `--no-default-features` `rewind-snip`, startup working-set trimming (`rewind-daemon` idle RAM reduced from ~189 MB to ~48 MB), and a scrollable Settings sidebar.

## Installation & Verification
- Download and run **`Rewind-Setup-x64.exe`** to install or update (or `Rewind-Setup-x64.exe --silent` for unattended install).
- **Note**: Binaries are unsigned (Windows SmartScreen prompt expected) and in-app updates are verified by SHA-256 digest only.
- **Checksums**: See attached `Rewind-Setup-x64.exe.sha256` and `Rewind-Setup-x64.exe.md5`.
