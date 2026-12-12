# Rewind v1.5.3

## What's New
- **Video backgrounds**: pick an MP4, MOV, MKV or WebM file as your background (Settings → Personalization). It loops silently, plays at real speed, and pauses while the window is unfocused, minimized, or a clip or dialog is open.
- **Background Blur works on video**, and Auto-Adjust Palette picks its accent color from the video's first frame.
- **Low memory use**: the video is decoded at reduced size (up to 960 px wide), with one frame in flight and one reused texture. A background video that stops working is retried at most every 5 seconds, and the last frame stays on screen meanwhile.

## Fixes
- **Recovering damaged recordings**: if a recording is cut off (crash, power loss, full disk), Rewind now keeps every complete packet before the cut and saves that part as a clip. Before, it failed with "Recording failed".
- **MKV trims**: clicking Save Trim or Save & Replace on an MKV clip now shows "MKV clips cannot be trimmed yet. Use an MP4 clip." instead of doing nothing.
- **Preview edges**: pixels that can't be decoded now show black instead of white.

## Installation & Verification
- Download and run **`Rewind-Setup-x64.exe`** below to install or update (or `Rewind-Setup-x64.exe --silent` for unattended install).
- **Note**: Binaries are unsigned (Windows SmartScreen prompt expected) and in-app updates are verified by SHA-256 digest only.
- **Checksums**: See attached `Rewind-Setup-x64.exe.sha256` and `Rewind-Setup-x64.exe.md5`.
