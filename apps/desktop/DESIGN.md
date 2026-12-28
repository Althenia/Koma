---
version: alpha
name: Koma desktop
description: Native Rust and GPUI Windows x64 surfaces.
surface: native
extends: ../../DESIGN.md
breakpoints:
  compact: 640
  rail: 960
  wide: 1280
controls:
  button: 32px
  nav: 40px
  focus: 2px
layout:
  sidebar: 192px
  collapsed: 56px
  min-width: 640px
  min-height: 360px
  cover: 152px
  list-row: 76px
components:
  button-primary:
    backgroundColor: "{colors.primary}"
    textColor: "{colors.on-primary}"
    rounded: "{rounded.action}"
    typography: "{typography.body}"
    height: 32px
  button-primary-hover:
    backgroundColor: "{colors.primary-hover}"
    textColor: "{colors.on-primary}"
  input:
    backgroundColor: "{colors.field}"
    textColor: "{colors.ink}"
    rounded: "{rounded.action}"
    typography: "{typography.body}"
---

# Open Shelf for Windows

## Overview

Native revision 1. The desktop is a shelf, a focused book or an uninterrupted page. The provider owns the sign-in form. Only its private WebView2 host belongs to Koma.

## Principles

Keep navigation stable. Make the default view useful before a search. Preserve the search, current item and page when the window changes.

## Rules

| ID | Status | Binding statement | Enforcing check |
| --- | --- | --- | --- |
| S1 | approved | Theme roles MUST match the root in light and dark. | `cargo test --locked -p koma-desktop --test design` |
| S2 | approved | Buttons MUST use stable content identities and typed states, NEVER captions for behavior. | review-only: activate repeated actions in separate rows |
| S3 | approved | The reader MUST give the page the entire stage when controls hide. | review-only: reader captures |
| S4 | approved | Changing layout MUST preserve collection membership and reading position. | review-only: switch all Library layouts and reopen |

## Appearance and privacy

Use Windows appearance for a new profile. An existing light or dark choice takes priority. The green trace is the default. A saved accent may replace it separately by mode; preview the closest readable shade before applying it. The blue focus edge and status roles stay independent. No-image mode reserves the same geometry and takes priority over revealing a flagged book. Locking or leaving the app clears a temporary reveal.

## Layout

Home gives the latest reading position priority. At 864px of usable width, include one other unfinished title if there is one. Short windows give the resume row a smaller cover to leave room for recent titles. Discover uses short, aligned feed links and keeps each source’s status and retry action together.

The desktop, sign-in helper and installer share one inset Windows icon. Load the caption and Alt+Tab sizes separately at the current display scale. Keep the full symbol in the compact rail and the full lockup in the expanded rail.

The rail is 192px expanded and 56px compact. Leave the command entry reachable when collapsed. Reserve 2:3 for a grid cover, including when unavailable. Grid columns follow available width: add a column for each 152px cover plus a 20px gutter. List uses aligned 76px rows. Gallery fits one book above a selectable filmstrip. Under 550px of height, show smaller thumbnails with titles on focus or hover. Waterfall preserves individual cover proportions at three densities.

## Responsive

Below 480px of height use 32px navigation rows so all eight destinations fit at 640 × 360. The stage scrolls independently. Below 960, prefer compact navigation and 16px margins; expand on demand. From 1280, allow 32px margins. Reflow controls before clipping. In the reader, retain the page anchor across resizing. Exercise 959/960 and 1279/1280 as well as the physical Windows display matrix.

## Components

| Part | Anatomy and behavior | Recovery |
| --- | --- | --- |
| Navigation | Icon, name, real count, 2px selection edge. Ctrl+1 through Ctrl+8 keep the original destinations even after reordering. | Collapse keeps names available and never switches route. The optional bottom bar follows the chosen scroll direction. |
| Commands | Ctrl+K, keyboard selection, Enter. Paste a gallery link here or use Ctrl+L directly. | Escape dismisses the top layer and returns focus. |
| Search | Ctrl+F, editable text, signed terms and source scope. Up/Down selects, Enter includes, Shift+Enter excludes. | Empty Backspace drops one chip. Retry affects only the failed source. |
| Categories | A multi-select menu beside Discover search starts at All. Choose Manga and Doujinshi to match either, in addition to the typed terms and tags. Keep the menu open for repeated choices. Only the closed selector shows a tooltip. The open selector and its options keep their accessible names without covering the menu. | Escape closes the menu. All or removing the last choice clears only the category restriction. |
| Action | Example: Resume. Primary fill carries the same foreground through hover and press. | Show a reason instead of a dead action. A pending operation cannot start twice. |
| Shelf | Cover, two-line title, page count, source and offline state. | Hold the slot on failure, expose the full title in details. |
| Details | Cover, title, contributor, tags, Read or Resume, download, shelves, previews. | Enter resumes while the page itself has focus. Back restores the exact origin, even after reading. |
| Reader | Edge tools, counter and seek track. Single or spread, direction and fit. | A missing page offers retry at that number. Never synthesize an extra page. |
| Transfers | Title, completed pages, status and applicable controls. | Pause at boundaries, retry errors, remove partial files on cancellation. |
| Sign-in | Shared E-Hentai and ExHentai account; separate nhentai account. Show lifetime before opening WebView2. | Distinguish canceled, denied and expired. Signing in is not a promise of access to both hosts. |

## Accessibility

Keyboard focus does not rely on hover. Use the same control name for tooltip and accessible label. A text selection needs a legible foreground; the caret uses focus. Do not recolor provider pages.

## Performance targets

On a Windows 11 x64 laptop with a 60 Hz display, 16 GB RAM and an SSD, use 5,000 synthetic books. Target a usable first window within 3 seconds, local filter and cached turn feedback within 100 ms, and a peak working set below 768 MiB after ten navigation cycles. A cold page may still be loading. Measure the first response separately from image completion. Emulation is diagnostic, not a Windows performance result.

## Verification

S1 uses the desktop design test. S2–S4 use [the Windows matrix](../../docs/FEATURE-MATRIX.md). No browser export proves native layout.

## Maintenance

Record decisions before edits, change tokens and consumers together, and run strict lint plus the drift check in the same change. Revision 1 adapts the selected reference for Windows, including narrow windows and a shared account.
