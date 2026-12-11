# Rewind v1.5.2

Thanks to [@redivonaut](https://github.com/redivonaut) for reporting #4 and contributing PR #5.

## What's Changed
- **Discord export for clips over 60s**: Removed the hard `60.5s` cutoff in the clip modal and context menu. Longer clips stay exportable and show the predicted output resolution and framerate in the tooltip and status banner before encoding, while post-encode size checks still enforce the `20 MB` cap.
- **Better quality & framerate retention**: Raised the HEVC preference threshold from `2.2 Mbps` to `4 Mbps` (`DISCORD_HEVC_MAX_VIDEO_BPS`) and tuned the HEVC resolution/framerate tiers (`1080p60` down to `2.1 Mbps`, `720p60` down to `900 kbps`), so 60s clips encode at `1080p60` and clips up to ~`2m 40s` stay `720p60`.
- **Hardware H.264 fallback**: Added hardware H.264 fallback if hardware HEVC fails before falling back to software encoding.
- **Updated translations & tour**: Updated the onboarding tooltip and German/Greek strings to match the new behavior.

## Installation & Verification
- Download and run **`Rewind-Setup-x64.exe`** below to install or update (or `Rewind-Setup-x64.exe --silent` for unattended install).
- **Note**: Binaries are unsigned (Windows SmartScreen prompt expected) and in-app updates are verified by SHA-256 digest only.
- **Checksums**: See attached `Rewind-Setup-x64.exe.sha256` and `Rewind-Setup-x64.exe.md5`.
