# ⏪ Rewind v1.2.0

## ✨ What's New
- 🎨 **Modern Installer**: Redesigned `Rewind-Setup.exe` with a dark shadcn UI, diffused logo glow, and a 🧹 **Clean (Fresh) Install** option (with red theme transition and full data/clips wipe warning).
- 👤 **Profile Customization**: Set your **Display Name** and custom 🖼️ **Profile Picture** (PNG, JPG, WebP, BMP, GIF) in **Settings → Personalization** or during first-time **Onboarding**, with a clean default user icon.
- 🖥️ **Desktop & Rewind Clip Icons**: Added a monitor icon for Desktop clips and the Rewind taskbar icon for Rewind clips.
- ⌨️ **Unbind Hotkeys**: Press `Esc` while rebinding any hotkey to set it to `None`.
- ⚡ **UI Polish**: Smoother tab transitions, unified icon styling, and refined input/control alignment across Settings.

## 🛠️ Bug Fixes & Stability
- 🎥 **Capture & Audio**:
  - Fixed Media Foundation / COM shutdown ordering and refcount leaks on capture or audio device retries.
  - Added support for encoder stream-change negotiation, runtime monitor resolution scaling, preferred GPU encoder selection, and custom GOP interval settings.
  - Fixed WASAPI sub-millisecond audio timestamp drift and audio playback buffer leaks.
  - Preserved replay buffer contents when changing buffer duration/bitrate; moved tray clip saving off the message loop thread.
- 🎬 **Playback, Trimming & Library**:
  - Fixed audio/video desync after trim seeks in Discord exports and audio range slicing in lossless MP4 trims.
  - Fixed MKV container size encoding for recordings larger than 268 MB and hardened MP4 box parsing against malformed files.
  - Fixed lingering file locks when closing the clip player early, improved 120fps seek accuracy, and fixed end-of-clip loop freezes.
  - Prevented thumbnail collisions between games, runaway quota pruning on locked files, and missing thumbnails after renaming clips.
- ⚙️ **System, Installer & UI**:
  - Made config saves atomic so crashes or locks cannot wipe settings, and preserved `0%` background brightness.
  - Upgraded daemon IPC to non-blocking multi-threaded named pipes so slow operations no longer stall UI updates.
  - Fixed fullscreen/window-visibility checks in game detection, prevented Explorer `"Rewind"` folders from triggering single-instance/close checks, and fixed uninstaller directory-lock failures.
  - Unlocked onboarding Step 3, fixed tour overlay layout on small windows, and fixed the Encoder Preference selector display.

## 📦 Installation & Checksums
Download and run **`Rewind-Setup-x64.exe`** below to install or update automatically. 🚀

- **Local `Rewind-Setup.exe` MD5**: `7F7F882218F603AE9DCBE4841AD4D035`
- **CI Build Checksums**: See attached `Rewind-Setup-x64.exe.md5` and `Rewind-Setup-x64.exe.sha256`
