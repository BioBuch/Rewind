# Rewind v1.5.4

Thanks to [@redivonaut](https://github.com/redivonaut) for contributing PR #8 (closes #6).

## What's New
- **Export Presets (Split Pill in Clip Player)**: Replaced the single `Discord 20MB` button with a split pill. Clicking the label exports immediately with your last-used preset; clicking the arrow opens a compact popover with presets and live resolution/framerate previews:
  - **Discord (<20 MB)**: existing `<20 MB` compressor (default).
  - **Custom Size Cap**: configurable `5–500 MB` size cap (persisted in `config.toml`) using the same retry/size-enforcement loop.
  - **H.264 Compatible**: broad-compatibility `1080p60` H.264 encode without a size cap.
  - **Original Quality**: lossless remux via `edit_mp4_lossless` with zero re-encoding.
- **Exports Folder & Clipboard**: Exports save under `%APPDATA%\Rewind\exports` (excluded from library storage limits) and copy straight to the clipboard.

## Installation & Verification
- Download and run **`Rewind-Setup-x64.exe`** below to install or update (or `Rewind-Setup-x64.exe --silent` for unattended install).
- **Note**: Binaries are unsigned (Windows SmartScreen prompt expected) and in-app updates are verified by SHA-256 digest only.
- **Checksums**: See attached `Rewind-Setup-x64.exe.sha256` and `Rewind-Setup-x64.exe.md5`.
