---
version: alpha
name: "Koma desktop"
description: "A typeset reading room for comics: covers and pages lead, controls recede."
surface: native
colors:
  ground: "#f3f3f9"
  raised: "#ffffff"
  hover: "#ededf8"
  selected: "#e1e1f0"
  recess: "#ebebf5"
  rule: "#c9c9dc"
  edge: "#5f6177"
  ink: "#191927"
  second: "#4d5065"
  third: "#5a5d72"
  accent: "#06614a"
  on-accent: "#ffffff"
  blue: "#2b5a84"
  amber: "#92400e"
  coral: "#943700"
  reader: "#0a0b0f"
typography:
  display:
    fontFamily: "Geist Pixel"
    fontSize: 28px
    lineHeight: 34px
  heading:
    fontFamily: "Geist Pixel"
    fontSize: 18px
    lineHeight: 24px
  body:
    fontFamily: "Geist"
    fontSize: 14px
    lineHeight: 20px
  label:
    fontFamily: "Geist"
    fontSize: 13px
    lineHeight: 18px
spacing:
  "4": 4px
  "8": 8px
  "12": 12px
  "16": 16px
  "20": 20px
  "24": 24px
  "28": 28px
  "32": 32px
rounded:
  none: 0px
  xs: 3px
  sm: 4px
  full: 9999px
controls:
  height-sm: 32px
  height-md: 34px
  height-lg: 40px
  hit-min-fine: 24px
layout:
  gutter: 32px
  gutter-compact: 24px
  side-panel: 440px
breakpoints:
  tight: 760
  narrow: 1000
  snug: 1180
components:
  button-primary:
    backgroundColor: "{colors.accent}"
    textColor: "{colors.on-accent}"
    typography: "{typography.body}"
    rounded: "{rounded.sm}"
    height: "{controls.height-md}"
themes:
  dark:
    colors:
      ground: "#0d0e13"
      raised: "#181922"
      hover: "#22232e"
      selected: "#2d2e3b"
      recess: "#0a0b0f"
      rule: "#34364a"
      edge: "#8e91a6"
      ink: "#f2f2fa"
      second: "#b4b6c7"
      third: "#9a9db2"
      accent: "#73e3bd"
      on-accent: "#0d0e13"
      blue: "#9cc5e8"
      amber: "#f6c36b"
      coral: "#ffb4a1"
      reader: "#0a0b0f"
---

# Koma desktop design

## Overview

Koma is a native Rust/GPUI reader for comics from ExHentai, nhentai and local folders. Covers, pages and titles carry the layout; navigation is quiet type in one top bar, and transfers live in Downloads while local enhancement work lives in AI. The values in this file are implemented in [`apps/desktop/src/theme.rs`](apps/desktop/src/theme.rs) and the shared components in [`apps/desktop/src/ui/components.rs`](apps/desktop/src/ui/components.rs). The brand mark and its rules live in [`apps/desktop/assets/brand/README.md`](apps/desktop/assets/brand/README.md). When this file and the code disagree, the code is the implemented behavior and this file is corrected in the same change.

## Principles

- **Artwork first.** Covers and pages get the space; chrome is text-weight, not boxes. No dashboard of equal bordered rectangles.
- **One accent, used sparingly.** The accent marks the chosen thing and the one primary action. Amber means "pay attention" (generated detail, problems you can fix). Coral means failure. Blue marks uncertain regions in the mask editor.
- **Local and honest.** Never claim work that did not happen. Generated pixels are always labeled as an approximation.
- **Keyboard parity.** Every control has a stable accessibility id, an accessible name and a key path.

## Rules

| ID | Status | Binding statement | Enforcing check |
|---|---|---|---|
| K1 | implemented | Every visible label MUST exist in English, 简体中文, 繁體中文, 한국어, Português (Brasil) and Русский with the same placeholders. | `apps/desktop/tests/locale.rs` |
| K2 | implemented | Every interactive control MUST carry a unique id listed in `docs/design/feature-map.csv`. | `python3 -B scripts/journeys --map-only` |
| K3 | implemented | Reconstructed areas MUST be labeled "generated detail is an approximation" wherever they are shown. | `scripts/journeys/flows.py` enhancing flow; review of the comparison chip |
| K4 | implemented | Pages MUST be processed only on this device; no control sends a page off the computer. | review-only: no network call in `apps/desktop/src/restore/pipeline.rs` |
| K5 | implemented | With reduced motion on, spatial transitions MUST be instant. | `theme::ENTER_MS`/`EXIT_MS` gated by `Desk::motion` |

## Colors

Semantic roles, light first, dark under `themes.dark`. `ground` is the window, `raised` holds popovers and sheets, `hover`/`selected` are tonal steps, `rule` separates rows, `ink`/`second`/`third` are the text ramp. The reader always sits on `reader` black with the dark palette regardless of theme, so pages are judged against the same surround. Overlays dim the view with `#0a0b0f` at 72% (dark) or `#191927` at 32% (light).

## Typography

Geist Pixel (Geist Pixel Square on Windows) for headings and display numbers; Geist Regular and SemiBold for everything else. CJK and Cyrillic fall back to the platform UI font (PingFang SC, Hiragino Sans, Apple SD Gothic Neo on macOS; Microsoft YaHei UI, Yu Gothic UI, Malgun Gothic on Windows). Body is 14/20; secondary hints use `second`; meta lines use 13 px.

## Layout

Page padding is 32 px, 24 px below the `narrow` breakpoint. Settings use a 240 px section list and an 860 px content column. Reader side panels are 440 px and cover the page below `narrow`. Setting rows are at least 66 px tall with the label and hint left, the control right, wrapping under at small widths.

## Responsive

| Class | Range | What changes | Why |
|---|---|---|---|
| tight | < 760 | Top bar drops words for icons | Labels stay whole |
| narrow | 760–999 | 24 px padding, reader header shows "Options" only, side panels overlay the page, the comparison view moves Versions under the stage | Pages keep their width |
| snug | 1000–1179 | Book beside the list is off | The list keeps two columns |
| wide | ≥ 1180 | Everything beside each other | — |

Required checks: 800×600 and 1366×768 in both themes for every enhancing state, plus the `SIZES` in `scripts/journeys/app.py` for the eight views.

## Elevation & Depth

Flat. In-flow content separates by tonal steps and 1 px rules. Only floating layers (popovers, menus, sheets, the setup card) use `raised` with a soft shadow, over a dimmed view.

## Shapes

Corners are 4 px on buttons, popovers, segmented controls and version rows; 3 px on small handles (the split grip). Covers and pages are square-cornered.

## Motion

Layers enter in 140 ms and leave in 100 ms; covers fly to details in 220 ms. Page turns use the page flip unless turned off. Reduced motion makes all of these instant. The enhancing views add no motion of their own: progress meters update in place.

## Icons

One family drawn in `Icon` (components.rs) at 16–20 px with accessible names from the control label. The mask tools use typographic glyphs (✥ + − × ⤢ ↶) at 16 px in 40 px targets with tooltips naming the key.

## Components

| Component | Purpose | Where |
|---|---|---|
| `button`, `action`, `icon_button` | Text, icon+text and icon buttons; kinds Primary, Secondary, Quiet, Selected, Accent, Danger | components.rs |
| `switch`, `check`, `segmented`, `stepper`, `dropdown`, `menu` | Inputs | components.rs |
| `setting_row`, `section_title`, `meter`, `progress_cells` | Settings rows and progress | components.rs |
| `side_panel` | 440 px reader panel with title and close | ui/reader/controls.rs |
| `popover`, `message` | Floating card, empty and error states | components.rs |

### Restoration states

Designed in Google Stitch (project "Koma, all screens", synthetic content) and built natively; the six reference screens are recipe, setup, compare, jobs, library selection and settings.

- **Enhance sheet** (`ui/restore/sheet.rs`). In the reader it is a side panel; from details or a Library selection it is a centered card titled with the book or "{n} books". Top to bottom: Pages (This page · Pages a–b · Whole book, with From/To steppers for a range), Auto with "In use", one switch per step (Find censored areas, Rebuild censored areas, Remove blur with Strength, Enlarge with 2×/4×), "Only find censored areas, change no pixels", then a summary block (Recipe as `Find → Rebuild` under Auto or with chosen steps in order, page count, storage estimate or "Masks only", graphics device), an amber note when rebuilding is on, and the actions: the primary "Enhance {n} pages" (or "Find censored areas on {n} pages"), "Remember for this book", "Use for all books". A meta line closes: "Stays on this device. Pages are never uploaded."
- **Setup card** (`ui/restore/setup.rs`). Size to download, space it takes, free space and graphics as facts; one meter; the current phase in words; Pause / Resume, Stop setup; problems in amber with their remedy. Reading continues behind it; Esc or the close button hides it and AI keeps a "Setting up enhancement · Show" row.
- **AI tab** (`ui/restore/jobs.rs`). A separate workspace with Library, Import and Enhancement settings shortcuts when empty. Device and storage in the header, one row per batch with title, state line, meter while running, and the controls that apply (Pause/Resume, Retry failed, Review or Compare, Stop).
- **Comparison view** (`ui/restore/compare.rs`). Replaces the reader's pages. Header: back, title and page, Fit (F), Actual pixels (1), zoom − % +, Original (O), Mask (M). Left a 56 px tool strip (Move H, Add A, Erase E, Leave out/take in X, Expand G, Undo ⌘Z, brush size). The stage shows the result with the original left of an accent split line and a 16×44 px grip; chips read "Original" and, in amber, "Enhanced · generated detail is an approximation". The mask overlays accepted areas in amber at 50% and uncertain ones in blue with a 1 px blue box. Right a 280 px Versions column (seed, size, steps, accepted), "Needs a look" with Take in / Leave out per uncertain area, Seed with New, and "Decensor (R)" for the selected mask using DiffusionCreamPy. Footer: key hints or the last message, Export… (folder, CBZ, revert), Discard and "Use this version".
- **Library picking** (`ui/restore.rs`, collections). Cmd/Ctrl-click toggles a book, Shift-click picks a run, X picks the selected cover; picked covers get the accent ring; a bar at the bottom says "{n} books picked" with Enhance… and Clear. Esc clears.
- **Settings → Enhancement** (`ui/restore/preferences.rs`). Default recipe, books with their own recipe, graphics, runtime state and size, each model's install state, device blockers in words, Set up now / Check and repair / Free graphics memory / Remove runtime and models / Add a downloaded model file…, and Storage: accepted pages, previews with Clear, the limit stepper, free space.

## Content

Plain verbs, sentence case, no exclamation marks. Say what happened and what to do next ("Graphics memory ran out. Close other apps that use the graphics card and retry."). Runtime and pipeline report typed states; only the interface words them.

## Accessibility

All controls are reachable by Tab and named; the comparison view is fully keyboard driven (arrows turn pages, Shift+arrows move the split, Alt+arrows pan, =/−/0/1 zoom, Space holds the original, Enter accepts, R reruns, Esc leaves). Text on every surface uses the `ink`/`second` roles, which meet 4.5:1 on `ground` and `raised` in both themes.

## Verification

- `cargo test -p koma-desktop --test locale` (K1), `python3 -B scripts/journeys --map-only` (K2).
- `python3 -B scripts/journeys --only "pages are enhanced"` captures every enhancing state at 1366×768 and 800×600 in both themes, keyboard first.
- Approved gallery: the Stitch screens above and the journey captures referenced from `docs/ACCEPTANCE.md`.

## Maintenance

Change this file in the same commit as the theme or component it describes.

## Do's and Don'ts

- Do keep originals visible at once; results replace them only when loaded and accepted.
- Do keep the accent for the chosen state and the one primary action per view.
- Don't add borders around content groups; use spacing and a rule.
- Don't show a generated area without its label.

## Exceptions

| Rule | Scope | Reason | Accessibility and consumer effect | Approved by | Review date |
|---|---|---|---|---|---|
