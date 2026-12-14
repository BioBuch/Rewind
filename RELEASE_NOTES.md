# Rewind v1.6.1

## What's Changed

### Playback & NVIDIA GPU Fix
- **Fixed NVIDIA GPU playback flashing and crash**: Restricted `WGL_NV_DX_interop2` zero-copy rendering to same-adapter AMD GPUs (via `WGL_NV_DX_interop2` extension and `wglGetProcAddress` checks), routing NVIDIA, Intel, and hybrid-GPU systems through the DXVA staging path. Added interop locking, `gl.flush()` before unlock, displayed-slot guards, and safe COM drop ordering before `MFShutdown` / `CoUninitialize`.
- **Fixed trim-start infinite seek loop**: Increased `seek_and_land` decode window to 450 ms, prevented playback position from snapping behind `trim_start_secs` on long-GOP 120 fps clips, stopped `trim_loop_seek` from re-seeking repeatedly while catching up, and removed duplicate unthrottled seeks during trim handle drags.
- **Fixed clip freeze during capture**: Stopped tearing down Desktop capture while previewing clips (which caused multi-second frozen frames in saved clips), gave player DXVA fair GPU scheduling (`SetGPUThreadPriority(0)`), tolerated transient decode errors before marking EOF, and nudged keyframe catch-up forward.

### Capture & Startup
- **Steady 120.00 fps recording**: Raised encode worker priority, added proactive async MFT output draining, increased encoder wait budgets, tuned `QualityVsSpeed` for `fps >= 100`, expanded the NV12 surface pool ceiling to 12, added phase-locked CFR slot stamping, and rounded MP4 `stts` durations for exact 120 fps timing.
- **Instant custom background on startup**: Preloads custom image or first video background frame synchronously before the first UI frame renders, eliminating the brief startup flash without background.

## Installation & Verification
- Download and run **`Rewind-Setup-x64.exe`** below to install or update (or `Rewind-Setup-x64.exe --silent` for unattended install).
- **Note**: Binaries are unsigned (Windows SmartScreen prompt expected) and in-app updates are verified by SHA-256 digest only.
- **Checksums**: See attached `Rewind-Setup-x64.exe.sha256` and `Rewind-Setup-x64.exe.md5`.
