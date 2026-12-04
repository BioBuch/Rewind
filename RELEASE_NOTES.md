# Rewind v1.4.4

## What's New
- **Discord Export Color & Alignment (`1440x1080` / Non-16-Aligned)**: Fixed NV12/P010 `plane_h` UV offset calculation in the Discord transcoder so 16-aligned decoder buffers (`1088` rows on `1080p` / `1440x1080`) no longer produce a green top bar or vertical chroma shift, and tagged BT.709 colorimetry on transcoded streams.
- **Windowed Game Detection**: Added executable fallback (`RobloxPlayerBeta.exe` / `RobloxPlayer.exe`), case-insensitive engine class matching, and Microsoft Store windowed app detection.

## Installation & Verification
- Download and run **`Rewind-Setup-x64.exe`** below to install or update (or `Rewind-Setup-x64.exe --silent` for unattended install).
- **Note**: Binaries are unsigned (Windows SmartScreen prompt expected) and in-app updates are verified by SHA-256 digest only.
- **Checksums**: See attached `Rewind-Setup-x64.exe.sha256` and `Rewind-Setup-x64.exe.md5`.
