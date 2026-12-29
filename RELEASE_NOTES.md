# Rewind v2.0.6

This update redesigns Settings across all three themes, adds mouse-wheel scrolling in "Up Next" and 5% volume steps over the clip player, lets presets record at their chosen resolution (including 4K 30 fps on smaller screens), improves CS2, Dota 2, and Minecraft Auto Clip, updates the Counter-Strike 2 logo, and fixes the Toggle Recording hotkey resetting to F10 after a restart.

## New
- **Redesigned Settings**: reorganized all eight Settings pages with icon-header cards and nested feature drawers across Rewind, Refresh, and Medal. Popup customization (`Display Duration`, `Opacity`, `Smooth Animation`, `Hide from Recordings`) now sits directly inside **Popup Notifications**, **Playback & Editing** (`Clip Editor` and `Clip Aspect Ratio`) sits under **Saving clips**, **Capture Sharpening** lives inside **Picture Adjustments**, and **Game Recognition** and **Clip Timing** sit cleanly inside their parent sections.
- **Clip player mouse-wheel controls**: scroll horizontally through **Up Next** with the mouse wheel, and scroll over the video player (windowed or fullscreen, all three themes) to adjust volume in exact 5% steps with an on-screen percentage badge.
- **Unrestricted preset resolutions**: selecting 720p, 1080p, 1440p, or 4K now records at that exact resolution even when your screen or game window is smaller (**Native** still follows your screen). On AMD GPUs, high-pixel-load presets such as 4K 30 fps and 1440p 60 fps automatically use faster encoder settings to prevent stutter.
- **Multi-language, multi-launcher Minecraft Auto Clip**: Minecraft (Java Edition) now discovers the newest `latest.log` across major launchers (`.minecraft`, Prism, PolyMC, Modrinth, CurseForge, ATLauncher, GDLauncher, Technic, FTB, Lunar), filters events to your own player name, and reads Minecraft's own language files for all 144 languages.

## Fixed
- **Toggle Recording hotkey resetting to F10**: disabling Toggle Recording (`None`) now stays disabled after restarting Rewind, and the Medal top bar no longer shows a fake `F10` keycap when the hotkey is unbound.
- **"Just watched" text fading on hover**: the "Just watched" label on clip cards now stays crisp at full opacity when hovering over the card across all three themes.
- **CS2 and Dota 2 Auto Clip**: GSI config files are now pre-written at startup and when Auto Clip is turned on (with Steam registry lookup), Dota 2 writes to `game\dota\cfg\gamestate_integration\`, and if CS2 or Dota 2 runs without sending events for 90 seconds, Rewind shows a one-time on-screen prompt explaining what to restart or add (`-gamestateintegration` for Dota 2).
- **Counter-Strike 2 logo**: switched to the official orange/blue CT silhouette icon and allowlisted Steam CDN fallback icons.
- **Rocket League Auto Clip**: marked as "Coming soon" until official Stats API integration is added.

## Good to know
- **Toggle Recording hotkey**: if you were hit by the F10 reset bug in v2.0.5, `F10` is already saved in your `config.toml` — disable it once more after updating and it will stay off.
- **4K recording**: 4K requires a capable hardware encoder and produces larger files; if a busy game stutters at 4K, step down to 1440p or 1080p.
- **Counter-Strike 2 logo**: if you already had the old CS2 icon cached, click **Refresh** next to **SteamGridDB Game Icons** in **Settings → Appearance → Integrations**.
- **Minecraft limits**: Java Edition only (Bedrock does not write a compatible log); Ender Dragon kills count on first defeat via its advancement; Wither kills are not logged by Minecraft; custom server nicknames or custom death messages may not match.
- Windows may show a SmartScreen warning because Rewind is unsigned.

## Install
Download and run **`Rewind-Setup-x64.exe`**. Silent install: `Rewind-Setup-x64.exe --silent`. Checksums are in `.sha256` and `.md5`.
