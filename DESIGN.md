---
name: Rewind
description: Local-only Windows 11 instant-replay clipper and gameplay recorder
colors:
  canvas: "#090909"
  surface-1: "#141414"
  surface-2: "#1C1C1C"
  surface-3: "#2A2A2A"
  hairline: "#262626"
  ink: "#FFFFFF"
  ink-muted: "#999999"
  success: "#22C55E"
  danger: "#F43630"
  recorder-off: "#FF7A3D"
typography:
  display: { fontSize: "62px", fontWeight: 700 }
  title-md: { fontSize: "32px", fontWeight: 600 }
  title-sm: { fontSize: "22px", fontWeight: 600 }
  body-lg: { fontSize: "18px", fontWeight: 400 }
  body: { fontSize: "15px", fontWeight: 400 }
  label: { fontSize: "14px", fontWeight: 500 }
  caption: { fontSize: "13px", fontWeight: 500 }
  micro: { fontSize: "12px", fontWeight: 500 }
rounded:
  menu-row: "10px"
  menu: "16px"
  card: "20px"
  dialog: "24px"
  button: "height / 2"
---

## Overview

This describes Rewind Theme V1, the default look (`UiTheme::Rewind`). The code is in `src/ui/v1.rs` and `src/ui/v1/`. Rewind Refresh (`UiTheme::RewindRefresh`) is a separate look built from the same parts, described at the end. Medal (`UiTheme::Medal`) still lives in `src/ui.rs`.

1. The clips are the color. The interface is black, gray and white.
2. One accent. White by default.
3. Nothing twice. A setting or a button lives in one place.
4. It is an app, not a website. Compact rows, no marketing text.
5. One big title and one main button per area.

## Colors

- Go one step lighter for each layer: `canvas`, `surface-1`, then `surface-2` or `surface-3`. Grays are neutral, never blue.
- With a background picture and Eco Mode off, cards are see-through: `glass(surface)` for anything that lies on the picture, `on_card(surface)` for anything on a card. The skin picks the strength from the picture brightness so muted text keeps 4.5:1. Popups and dialogs stay solid. With Eco Mode on everything is solid.
- Use the named colors in `v1.rs`. Do not type hex values into screens.
- `danger` is only for delete, discard, recording and a muted sound icon. It never follows the accent.
- The accent touches switches, sliders, the storage ring, the main button, the selected tab, the logo and the glow. It never colors normal text, borders or cards. White, Purple and Blue have fixed values; every other accent is derived from its color.
- One glow sits on the top right corner of the window, above the canvas or background picture and below everything else.

## Typography

The design calls for Geist. Until its files ship with the app, Segoe UI, Segoe UI Semibold and Segoe UI Bold are used. Greek always uses Segoe UI, because Geist has no Greek letters.

## Layout

- Top bar, 64 high: logo, recorder button, Home, Library, Favorites, Settings, search, storage ring, updates, window buttons. The storage number hides when the window is narrow.
- Home: game cards on the left, recorder controls on the right, recent captures below.
- Library and Favorites: filter row, sort menu, clip grid. Selecting clips opens the bar at the bottom.
- Clip: the video with its controls on it on the left, Details on the right. In the Rewind look an Up Next row lies under the video when at least 72 px are free. The editor puts the timeline there instead.
- Settings: menu on the left, one page of cards on the right, at most 900 wide. Settings use smaller type and controls than the rest of the window: they are drawn inside `compact(…)` from `widgets.rs`.
- Drawn at 1440 x 900. It must also work at 960 x 600. App Size scales everything: Auto, 100%, 125% or 150%.

## Components

- Shared parts are in `src/ui/v1/widgets.rs`: `pill`, `button_at`, `toggle_at`, `slider_at`, `popup`, `menu_option`, `dialog`. Use these before drawing a new one.
- The in-game popup is a 40 high pill drawn in `src/overlay/win32_toast.rs`: `surface-1`, a hairline, a dot, then the title and a muted detail. Green dot for saved, red while capturing, gray when a recording stops. The accent does not touch it. It stands still once it is shown.
- Every control has hover, pressed, disabled and keyboard focus states. Every icon button has a hover label.
- Escape closes the open menu first, then the screen under it.
- Deleting for good needs a hold. Move to Trash is one click, with Undo in the message that follows.

## Motion

All timings and helpers live in `src/ui/v1/motion.rs`:

| Name | Time | Used for |
| --- | --- | --- |
| Press | 0 s | A click changes the screen in the first frame. |
| Quick | 0.15 s | Hover, menus and dialogs opening, selection marks, pictures the first time they load. |
| Exit | 0.10 s | Menus, dialogs and the clip page closing. |
| Move | about 0.22 s, a spring without overshoot | The highlight in tabs, filters and the settings menu, cards changing place, a clip growing out of its card. |
| Page | 0.18 s | Changing the tab or the settings page. |

- Input always wins. A closing layer takes no clicks, and an interrupted animation continues from where it is.
- Cards slide only along a row or column, and only when at least half of the visible cards stay. Larger changes are one short fade.
- The player controls lie on the video in both looks. In the Rewind look they fade out when a playing clip is left alone for 2 seconds. Its editor timeline slides in from the right and pushes the Up Next row out to the left. Closing the editor does the reverse. The timeline ends left of Details, never under it, and Details itself never moves. Its title is 24 px, centered on the 40 px round buttons beside it. Hovering the title shows a field, and a click renames the clip in place. There are no Previous and Next buttons: the Up Next row and the arrow keys do that.
- Rewind look: a Speed slider (0.5x to 2x in steps of 0.25) lies in Details under Show folder location, in the same place in the player and the editor. In the player it only changes how the clip is watched. In the editor it changes what is saved, copied and exported, for the whole clip. Opening the editor starts at 1x. Voices keep their pitch.
- With Windows "Animation effects" off or in Eco Mode nothing travels; layers only fade.
- A still window stops drawing after 2 seconds, so an animation without input must ask for its own frames with `request_repaint` or `request_repaint_after`, and stop when it is done.
- Slow one-time work (preparing the video painter, returning memory to Windows) waits for half a second without input, so it never lands inside an animation. If the mouse never rests, the video painter is prepared two seconds after the window opens, in a frame without a click.
- The Medal theme keeps its own animations.

## Words

- Every visible string goes through `tr_ui`, with a German and a Greek entry in `src/i18n.rs`.
- Buttons grow with their text. Never fix the width of a text button.
- Short and direct. Capitals for page names and buttons.
- Do not add telemetry, cloud prompts or anything that covers the clips.

## Rewind Refresh

A separate theme next to Rewind and Medal, chosen in Settings, Appearance. It never changes how the other two look.

- `src/ui/v1/skin.rs` holds both sets of colors. Shared parts ask it for a color (`canvas()`, `surface_1()`, `ink()`) or for a size with `pick(rewind, refresh)`. Never write a Refresh value outside `pick` or the skin.
- `src/ui/v1/shell.rs` draws what only Refresh has: a 48 high top bar, a 58 wide icon rail on the left, and the rounded page panel.
- The top bar shows back and forward, the game name, Clip, Rec, search, the bell and the profile. Replay, Auto Clip, Mic and quality are in the menu under the game name. A small icon next to the name marks each of the three that is off. Rec turns red and counts the time while it records.
- A click around the grey clip card closes the clip, like the X.
- Colors: shell `#0A0A0A`, panel `#121212`, card `#1B1B1B`, raised `#282828`, text `#F7F7F7`, muted text `#A6A6A6`, dim text `#949494`. A test in `skin.rs` keeps text at a contrast of 4.5 or more.
- Selected filters and segments are white with dark text. The accent marks what is on: switches, sliders, the menu choice, the rail marker and the main button.
- Corners: 20 for dialogs, 12 for large buttons, 9 for small ones. Details on one line are separated with a dot (`•`).
- Settings rows have an icon box and no lines between them.

## Settings pages

All three themes share the same eight pages, listed once as `PAGES` in `src/ui/v1/settings.rs`: Video, Audio, Clipping & Storage, Auto Clip, Hotkeys & Overlay, Appearance, System and Info. The menu groups them under Recording, Clips, In game and App.

- A page has headings, and rarely used options sit in a closed Advanced section at its end.
- Every row title is also in `PAGES`, because search uses that list. Two tests check that no setting is missing, one for the Rewind themes and one for Medal.
- A new setting goes into both `src/ui/v1/settings.rs` and the Medal page in `src/ui.rs`.
- Colors change new recordings only. Keystrokes are drawn into new clips only, are off by default and are marked Experimental. The text next to that switch must say that viewers can see the keys.

## Info page

Info is always the last entry in the settings menu of every theme. The names and links live once in `src/ui/info.rs`; a test checks the texts and the position.
