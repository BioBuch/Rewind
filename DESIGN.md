---
name: Rewind
description: Local-only Windows 11 instant-replay clipper and gameplay recorder
colors:
  bar-bg: "#0e0e11"
  sidebar-bg: "#0d0d10"
  card-bg: "#141418"
  card-hover: "#1c1c21"
  pill-bg: "#18181c"
  popover-bg: "#141418"
  icon-box-bg: "#242428"
  divider: "#222226"
  track-bg: "#2a2a2e"
  nav-hover-bg: "#202024"
  text-primary: "#eef2f8"
  text-muted: "#8691a5"
  text-dim: "#7a869a"
  replay-green: "#34d399"
  star-gold: "#facc15"
typography:
  ui-heading:
    fontFamily: "Segoe UI, system-ui, sans-serif"
    fontSize: "16px"
    fontWeight: 600
    lineHeight: 1.25
  ui-body:
    fontFamily: "Segoe UI, system-ui, sans-serif"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: 1.4
  ui-caption:
    fontFamily: "Segoe UI, system-ui, sans-serif"
    fontSize: "12px"
    fontWeight: 400
    lineHeight: 1.3
rounded:
  sm: "6px"
  pill: "7px"
  card: "10px"
  modal: "18px"
  full: "9999px"
spacing:
  xs: "4px"
  sm: "8px"
  md: "14px"
  lg: "18px"
components:
  dropdown-pill:
    backgroundColor: "{colors.pill-bg}"
    textColor: "{colors.text-primary}"
    rounded: "{rounded.pill}"
    height: "28px"
  bulk-bar-button:
    backgroundColor: "{colors.nav-hover-bg}"
    textColor: "{colors.text-primary}"
    rounded: "{rounded.sm}"
    height: "26px"
  modal-action-pill:
    backgroundColor: "{colors.pill-bg}"
    textColor: "{colors.text-primary}"
    rounded: "{rounded.pill}"
    height: "34px"
---

## Overview

Rewind (`rewind.exe`) is a native Windows 11 `eframe`/`egui` desktop clipper operating in **Operate** mode. The interface prioritizes scanability, low visual noise, and instant access to capture controls, clip playback, lossless IDR-keyframe trimming, and one-click `< 20 MB` Discord export.

## Colors

- **Surfaces**: Deep neutral charcoal hierarchy (`bar-bg` `#0e0e11`, `sidebar-bg` `#0d0d10`, `card-bg` `#141418`, `card-hover` `#1c1c21`). When a custom wallpaper or ambient theme is active, `UiPalette::from_ambient` derives translucent surfaces from the wallpaper's ambient color with a radial `THEME_SWEEP` transition.
- **Text**: `text-primary` (`#eef2f8`) for headings, active labels, and clip titles; `text-muted` (`#8691a5`) for metadata and descriptions; `text-dim` (`#7a869a`) for secondary readouts like storage capacity.
- **Semantic Accents**: `replay-green` (`#34d399`) indicates active Instant Replay readiness; `star-gold` (`#facc15`) marks favorited clips; destructive actions use muted crimson fills with `#fca5a5` text. User-selected `AccentColor` drives active navigation highlights, toggles, and focus strokes, with automatic foreground contrast via `contrasting_fg` (`lum > 175` -> dark ink `#101216`, else `#ffffff`).

## Typography

- Uses `egui` proportional system typography (`Segoe UI` on Windows 11).
- Modal titles use `16px–24px` strong weight; primary body/control labels use `12px–13px`; compact telemetry/badge labels (such as the sidebar storage ring) use `8.5px–11px`.
- All user-facing strings route through `tr_ui` (`src/i18n.rs`) supporting English, Deutsch, and Greek, sizing interactive pills via `.chars().count()` for multi-byte UTF-8 safety.

## Layout

- **Top Bar**: Capture status (`Desktop • Ready` / active game), replay length/hotkey selector (`F8 Clip 2m`), encoder quality selector (`Native 120fps`), search, `Rec`, `Replay On` toggle, notifications, avatar, and window controls.
- **Left Icon Rail**: `Home`, `All Clips` (with count badge), `Favorites`, `Folders`, bottom `Storage` ring (navigates directly to `SettingsCategory::Storage`), and `Settings` gear.
- **Main Stage**: `Your Games` quick-filter cards above filter pills, sort dropdown (`Newest`, `Oldest`, `Longest`), view-mode switch (`Grid` / `List`), and responsive clip grid/list.

## Elevation & Depth

- Flat dark layering with subtle 1px hairline borders (`border` / `border-bright`) separates cards, pills, and popovers.
- Floating overlays (bulk action bar, status toast, modals, onboarding tour) use `Order::Tooltip` with translucent backdrop dimming and soft drop shadows.

## Shapes

- Controls and dropdown pills use `7px` radius (`6px` for compact bulk-bar actions).
- Cards and floating bars use `10px–14px` radius; onboarding and tour modals use `18px–22px`; status dots and primary onboarding pills use full pill rounding.

## Components

- **Status Toast**: Spring-animated bottom-center banner (`3.5s` display duration via `exit_start`, extending until dismissed when an `Undo` action is present).
- **Bulk Action Bar**: Appears on multi-clip selection with `Export to Folder`, `Favorite`/`Unfavorite`, `Delete` (two-step confirmation), and `Clear`.
- **Modals & Tour**: Close-window tray notice (`render_close_notice_modal`), 4-step first-run onboarding, and 4-step spotlight tour (`render_onboarding_and_tour`).

## Do's and Don'ts

- **Do** route every visible string through `tr_ui` and size pills with `.chars().count()`.
- **Do** keep foreground contrast legible on bright user-selected accent colors via `contrasting_fg`.
- **Don't** add telemetry, cloud prompts, or unnecessary chrome that obscures gameplay clip thumbnails.
