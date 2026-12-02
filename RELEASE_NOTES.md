# Rewind v1.4.0

## Performance & Capture Pipeline
- **Lower In-Game Overhead**: Removed per-frame immediate `D3D11` context `Flush()`, lowered GPU thread priority (`SetGPUThreadPriority(-1)`), reduced video capture thread priority (`THREAD_PRIORITY_BELOW_NORMAL` without MMCSS), and tuned audio capture priority (`THREAD_PRIORITY_NORMAL` with AVRT `Pro Audio`).
- **Bounded Memory & Pools**: Added `48 MB–4 GB` auto-sized ring buffer budget (`clip_mb * 1.15 + audio + 16 MB`), 48 MB NV12 frame pool, 96 MB player frame pool, 256-entry thumbnail LRU with 2-worker decode pool, and 2-worker game art queue.
- **UI Responsiveness & DPI Polish**: Virtualized 4-column clip grid, non-blocking startup IPC with 3s overlapped pipe timeout, snapped font sizes to integer pixels, width-accurate ellipsis (`…`), persisted window geometry, and full **English / Deutsch / Greek** localization.

## Reliability & Data Safety
- **Process Survival & Safe Shutdown**: Enabled `panic = "unwind"` so the daemon worker supervisor (`catch_unwind`) is active in release builds; daemon refuses IPC shutdown while recording is active and joins in-flight finalizers (10s timeout) on exit.
- **No Silent Overwrites or Index Loss**: Millisecond + sequence clip naming (`create_new`/no-overwrite muxing), 500 MB free-space pre-flight, root-scoped library sync with >20% missing-row circuit breaker, single-pass quota eviction excluding the just-saved clip, and streaming MP4 lossless trim with cancel support.
- **Long Paths, Bounds & Audio Recovery**: `\\?\` verbatim path handling for >260 char paths, clamped DB dimensions/FPS (`16..=16384`, `1..=480`), 2 MB IPC line cap, `ctts` B-frame box emission, stale fullscreen marker recovery, and audio disconnect notifications.

## Installation & Verification
- Download and run **`Rewind-Setup-x64.exe`** below to install or update.
- **Note**: Binaries are unsigned (Windows SmartScreen prompt expected) and in-app updates are verified by SHA-256 digest only.
- **Checksums**: See attached `Rewind-Setup-x64.exe.sha256` and `Rewind-Setup-x64.exe.md5`.
