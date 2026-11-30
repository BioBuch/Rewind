# ⏪ Rewind v1.3.2

## ✨ What's New
- ⌨️ **Toggle Instant Replay Hotkey**: Added a **Toggle Instant Replay** bind in **Settings → Hotkeys** to turn the instant replay buffer On or Off anytime without opening the UI.
- 🔍 **Sharper Clips & Crisp Playback**:
  - Enabled `D3D11_VIDEO_USAGE_OPTIMAL_QUALITY` with driver auto-smoothing disabled (`VideoProcessorSetStreamAutoProcessingMode(false)`) for both capture and playback.
  - Tuned CQP sharpness (`cqp_qp - 2`, `qp_p = qp_i`, Balanced preset at `<= 60fps`) across NVIDIA, AMD, and Intel, and defaulted **GPU CAS Sharpening** to **Light** (`0.42`).
  - Removed playhead interpolation lag and bilinear magnification smoothing in the clip player.

## 🛠️ Bug Fixes
- 🛑 **No More 1-Second Clips When Replay Is Off**: Pressing the save clip hotkey while Instant Replay is turned Off now cleanly refuses to save instead of capturing a 1-second clip.

## 📦 Installation & Checksums
Download and run **`Rewind-Setup-x64.exe`** below to update automatically. 🚀

- **Local `Rewind-Setup.exe` MD5**: `44BCF9F9F2EE5882DA35B4A9CF0B79B3`
- **CI Build Checksums**: See attached `Rewind-Setup-x64.exe.md5` and `Rewind-Setup-x64.exe.sha256`
