# Rewind v2.1.0

Upload clips to your own Google Drive, use Rewind with a controller, and share your setup with a code. Rewind is now on the [Microsoft Store](https://apps.microsoft.com/detail/9PC3F4TT0Z71) too.

## What's New
- **Google Drive (optional)**: connect your own Drive in Settings, upload a clip with one button and copy a link that anyone can open. Automatic upload is off by default and waits while you play. Rewind can only see the files it created.
- **Choose where a clip is deleted**: for a clip that is also on Google Drive, pick this PC, Google Drive, or both. You can also right-click a clip and choose **Remove from Google Drive**. A clip that exists only on Google Drive is never removed by accident.
- **Controller support**: browse the library, play and trim clips with an Xbox or PlayStation controller. PlayStation controllers work without DS4Windows.
- **Controller hotkeys**: save a clip with **View + RB**, or open Rewind over your game by holding **View + Menu**. Change them in Settings.
- **Controller overlay**: show your button presses in new recordings with an Xbox, PS5, PS4 or generic layout.
- **Share your setup**: copy a short `RWD1:` code with your theme, overlay, video settings or hotkeys. Folders, audio devices and passwords are never in the code.
- **Second Save Clip hotkey** with its own clip length, and **Stretch Recording to 16:9** for 4:3 games.

## Fixes
- Hovering a clip card plays its preview again in the Rewind and Refresh themes.
- A manual recording starts the moment you press the key. Before, up to 2 seconds at the start could be missing.
- Two edits saved in the same second no longer replace each other.
- A manual recording keeps one picture size when the game changes resolution.
- Music apps with a separate helper process are no longer recorded a second time as game audio.
- Browsers, media players and folders named like a game are no longer detected as that game.
- Auto Clip counts multi-kills correctly, skips CS2 warmup and ignores round wins without a kill.
- Updates and Setup wait until a running recording is saved, and tell you when Rewind runs as Administrator and cannot be closed.
- An emptied clips folder no longer clears your library. Rewind asks first.

## Good to know
- Updating from 2.0.9 still uses the old updater. If it says Rewind is still running, quit Rewind from its tray icon and run Setup again.
- The Microsoft Store version gets its updates from the Store and can arrive later than this release.
- New texts are translated into German and Greek. Arabic, Russian and French show some of them in English for now.
- Windows may show a SmartScreen warning because the installer is unsigned. The Microsoft Store version does not show it.

## Install
Download and run **`Rewind-Setup-x64.exe`**. Silent install: `Rewind-Setup-x64.exe --silent`. Checksums are in `.sha256` and `.md5`.
