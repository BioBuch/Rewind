# Rewind v1.6.0

## What's Changed

### Zero-Copy Playback & Instant Clip Open
- **DX11-to-OpenGL zero-copy player (`WGL_NV_DX_interop2`)**: Video frames decode on the GPU (`DXVA`) and render directly from a 10-slot D3D11 texture ring into OpenGL with rounded-corner SDF shading and zero CPU readback. The CPU staging fallback stays intact for unsupported drivers.
- **Instant clip modal & synced 0:00 launch**: Persistent DX11 player device, batch OpenGL ring pre-warming during the thumbnail pulse, two-stage audio loading (fast first 10s plus a quiet low-priority remainder), and automatic Desktop replay pause while watching clips remove the 1-2s open stutter.
- **High-refresh-rate & Discord stream fixes**: Removed `MF_LOW_LATENCY` decode bottlenecks, added monitor refresh-rate pacing with forward MP4 keyframe catch-up for clips above 120 fps, stopped hidden background UI from rendering behind an opaque clip modal so Discord screenshares stay smooth, and added a 1px off-screen pad in borderless fullscreen to prevent OpenGL Direct Flip DWM bypass (0 fps Discord stream).

### Capture, HDR & Low-End / Eco Mode
- **GPU HDR tone mapping & 120 fps capture**: Added an HLSL D3D11 pixel shader for `DuplicateOutput1` HDR-to-SDR tone mapping, adaptive `QualityVsSpeed`, scene-change IDR boosts, dynamic CQP nudging, cached H.264 120 fps probing, and adaptive sub-millisecond capture pacing.
- **Low-End / Eco Mode**: New **Eco Mode** (`Off` / `Auto` / `On`) in **Settings -> Capture** scales down background UI blur, thumbnail/decode budgets, and capture overhead on battery or lower-spec PCs.
- **Native resolution & budget handling**: Added `Native` resolution with source-aware RAM budgeting and non-blocking capacity alerts in the quality selector.

### Transcoder, Voice Trigger & UI
- **Black-bar export fix**: `scale_nv12_frame` now keeps the visible source size, so Discord and preset encodes no longer add stray black bars.
- **More reliable "Rewind, clip that"**: 80 Hz high-pass filter, adaptive noise-floor VAD, speech AGC, accent-tolerant phoneme variants, wider keyword beam search, and trigger errors surfaced in logs and events.
- **Library & UI polish**: Timeline hover frame previews, working side scrollbar in Clips, async off-thread game icon/cover decoding with LRU caps, working-set trim on modal close, and safe `rename_clip` rollback.

## Installation & Verification
- Download and run **`Rewind-Setup-x64.exe`** below to install or update (or `Rewind-Setup-x64.exe --silent` for unattended install).
- **Note**: Binaries are unsigned (Windows SmartScreen prompt expected) and in-app updates are verified by SHA-256 digest only.
- **Checksums**: See attached `Rewind-Setup-x64.exe.sha256` and `Rewind-Setup-x64.exe.md5`.
