# Rewind v2.0.0

Rewind has a new look, Auto Clip can read your kills in Valorant, and you can now change the speed of a clip. This release also fixes lost recordings, stuttering clips and high memory use.

## New
- **New design and website by [Louss](https://www.instagram.com/louss.work)**: a new Rewind theme with see-through cards over your background picture, plus a redesigned Rewind website. Rewind Refresh is a second new theme, and Medal is still there. Pick one in Settings > Appearance.
- **New clip page (Rewind theme)**: an Up Next row under the video, a Details panel that stays in place, and an editor timeline that slides in. Click the title to rename a clip.
- **Clip speed (Rewind theme)**: play a clip from 0.5x to 2x. In the editor, the speed also applies to the clip you save, copy or export. Voices keep their normal pitch.
- **Valorant kills in Auto Clip (Alpha)**: Rewind reads the kill feed and round score from the picture it already records. It does not read game memory. Turn on Auto Clip, then Kills (Screen) for Valorant.
- **Keystrokes in clips (Experimental)**: show your keys and mouse buttons in new recordings, with your choice of corner, size and opacity. It is off by default. The optional Desktop mode can show parts of what you type, including passwords.
- **Recording colors**: brightness, contrast, saturation and hue for new recordings, with a live preview.
- **Simpler settings**: 8 pages in every theme, sections that fold, and a search that jumps to the right setting.

## Changed
- Auto clips now save without a sound or popup, and a new one starts where the last clip ended.
- Auto Clip now shows "Coming soon" for Fortnite, Apex Legends, Overwatch 2, Rainbow Six Siege, Call of Duty, Rust, PUBG and GTA V. It only guessed from loud sounds in these games. Your clip hotkey still works in them.
- The clip popup is now a small pill in the Rewind themes.
- Capture Sharpening now also works at Native resolution. Files can get about twice as big.

## Fixed
- A recording is kept if Rewind closes before the video is saved.
- Tabbing out of a game no longer splits a recording when the window size changes by a few pixels.
- Clips no longer show pictures out of order when the video encoder is busy.
- Sound after a quiet moment no longer starts too early.
- Discord, size-capped and H.264 exports now leave out the parts you cut or muted.
- One unreadable setting no longer resets all your settings.
- Exporting several clips with the same name no longer overwrites files.
- Web pages can no longer send fake game events to Rewind.
- A fresh install moves videos in a custom clips folder to the Recycle Bin instead of deleting them.
- Rewind's own snipping window no longer counts as a game.

## Lighter
- Rewind frees memory it used to keep after a game starts or closes.
- The window stops redrawing about 2 seconds after your last input when nothing moves.
- Voice Clip uses much less processor time in a quiet room.
- Rewind removes its old update installers.

## Good to know
- If you go back to v1.7.3, it can reset your settings, because it does not know the new White accent color.
- Windows may show a SmartScreen warning because Rewind is not signed yet.
- Clip hotkeys do not work while a game runs as administrator.

## Install
Download and run **`Rewind-Setup-x64.exe`**. For an unattended install, use `Rewind-Setup-x64.exe --silent`. Checksums are in the attached `.sha256` and `.md5` files.

Thanks to [Louss](https://www.instagram.com/louss.work) for the design and the new website, and to [redivonaut](https://github.com/redivonaut) for contributing.
