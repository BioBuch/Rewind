# Rewind v1.7.0

## Highlights

### 120 fps Playback & VSync
- **GPU YUV→RGB Shader Playback (`paint_nv12_frame`)**: Prioritizes multi-threaded Media Foundation NV12 decode with direct OpenGL YUV→RGB shader rendering for full 120 fps playback without slow DXVA staging readbacks.
- **Display-Matched VSync**: Added live **VSync / Refresh Rate** telemetry in Settings comparing active monitor refresh rate, UI FPS, and video player FPS.
- **Instant Click-to-Pause**: Clicking the video surface or Play/Pause button toggles playback immediately on pointer press even while moving the mouse.

### Clip Editor & UI Polish
- **Medal Theme**: Added Medal-inspired layout with persistent top bar and sidebar, `Details` inspector, `Copy` action, and smooth card-to-player zoom transition.
- **Faster Filmstrip Loading**: Switched editor timeline thumbnails to progressive streaming (`extract_filmstrip_stream`) with single-pass decoding for short clips (`<= 12 s`) and `16 ms` UI refresh while loading.
- **Aligned Timeline & Modern Neutral Palette**: Removed blue-slate tint across the editor in favor of neutral zinc/obsidian tones, and aligned the time ruler, `Clip` track, and all audio waveform tracks (`Game Audio`, `Voice`, `Music`, `Microphone`) to the exact same horizontal bounds.
- **Responsive Modal & Navigation**: Wrapped footer action buttons cleanly on narrow/high-DPI windows, centered the modal with symmetrical on-top prev/next chevrons, and kept top bar + sidebar clickable during playback and editing (including after exiting fullscreen).

### Capture & Replay Buffer
- **Full-Length Replay Clips**: Stopped clearing the RAM ring buffer on window handle refreshes, added GOP IDR headroom, and raised CBR bitrate headroom to `180%` so saved clips match the selected duration.
- **Includes `v1.6.1` fixes**: `WGL_NV_DX_interop2` same-adapter AMD guard (fixing NVIDIA flashing/crashes), trim-start seek loop fix, non-freezing preview during capture, steady `120.00 fps` CFR recording, and instant custom background preload.

## Installation & Verification
- Download and run **`Rewind-Setup-x64.exe`** to install or update (or `Rewind-Setup-x64.exe --silent` for unattended install).
- **Note**: Binaries are unsigned (Windows SmartScreen prompt expected) and in-app updates are verified by SHA-256 digest only.
- **Checksums**: See attached `Rewind-Setup-x64.exe.sha256` and `Rewind-Setup-x64.exe.md5`.
