---
version: alpha
name: Koma
description: An illustrated reading room for Windows.
surface: brand
colors:
  stage: "#f8f9ff"
  surface: "#eff4ff"
  surface-1: "#eff4ff"
  surface-2: "#e5eeff"
  ink: "#0b1c30"
  muted: "#48586e"
  rule: "#647387"
  selection: "#d6e5fb"
  focus: "#2a67b3"
  info: "#235797"
  primary: "#006948"
  primary-hover: "#00583c"
  on-primary: "#ffffff"
  attention: "#6e5225"
  attention-subtle: "#fef3e7"
  danger: "#9c3039"
  danger-subtle: "#fff2f0"
  field: "#ffffff"
  reader: "#0b0e13"
themes:
  dark:
    colors:
      stage: "#141a23"
      surface: "#0b0e13"
      surface-1: "#18202b"
      surface-2: "#1f2833"
      ink: "#dce6f8"
      muted: "#a8b4c8"
      rule: "#728198"
      selection: "#1b2a3d"
      focus: "#62a2e7"
      info: "#62a2e7"
      primary: "#6bdba8"
      primary-hover: "#8cebc1"
      on-primary: "#0b0e13"
      attention: "#f0be62"
      attention-subtle: "#1c0e00"
      danger: "#ef7d84"
      danger-subtle: "#280207"
      field: "#0b0e13"
      reader: "#0b0e13"
typography:
  display:
    fontFamily: "Geist Pixel Square"
    fontSize: 32px
    fontWeight: 400
    lineHeight: 40px
  title:
    fontFamily: "Geist Pixel Square"
    fontSize: 24px
    fontWeight: 400
    lineHeight: 32px
  shelf:
    fontFamily: "Geist Pixel Square"
    fontSize: 18px
    fontWeight: 400
    lineHeight: 24px
  book:
    fontFamily: Geist
    fontSize: 15px
    fontWeight: 600
    lineHeight: 20px
  body:
    fontFamily: Geist
    fontSize: 13px
    fontWeight: 400
    lineHeight: 20px
  folio:
    fontFamily: "Geist Pixel Square"
    fontSize: 14px
    fontWeight: 400
    lineHeight: 20px
  meta:
    fontFamily: Geist
    fontSize: 12px
    fontWeight: 400
    lineHeight: 18px
motion:
  duration:
    press: 0ms
    enter: 140ms
    exit: 100ms
    cover: 220ms
  easing:
    standard: cubic-bezier(0, 0, 0.2, 1)
icons:
  grid: 24
  sizes: [16, 20, 24]
  stroke:
    "16": 2
    "20": 2
    "24": 2
spacing:
  unit: 4px
  gap: 8px
  inset: 12px
  margin: 16px
  gutter: 20px
  shelf: 24px
  page: 32px
rounded:
  page: 0px
  action: 4px
  overlay: 8px
---

# Koma

## Overview

[Open Shelf](docs/design/README.md), revision 1. A reader should recognize the cover, see the page they left and resume it with a single action. [Compare the compositions](docs/design/compositions.jpg) and [Library views](docs/design/library.jpg). The [desktop contract](apps/desktop/DESIGN.md) covers interaction and sizing.

## Principles

A quiet room: give the art the most space. A precise index: align small labels and keep the order stable. An honest collection: show no activity until it exists. The first visit gives two routes, discovery and source setup.

## Rules

| ID | Status | Binding statement | Enforcing check |
| --- | --- | --- | --- |
| B1 | approved | Koma MUST keep Studio Core tonal roles, opaque chrome and square window edges. | `cargo test --locked -p koma-desktop --test design` |
| B2 | approved | Headings and folios MUST use Geist Pixel Square. A missing glyph MUST fall back, not disappear. | review-only: typography at four Windows scales |
| B3 | approved | A cover MUST retain its slot during loading and failure. NEVER use example books as production data. | review-only: empty, loading and retry captures |
| B4 | approved | The mark MUST use the supplied transparent panel geometry at every size. | `scripts/brand_test.py` |
| B5 | approved | Motion MUST respect Windows reduced motion and NEVER move the hit target. | review-only: pointer, keyboard and reduced-motion runs |

## Colors

Studio Core sets the paper, ink and green trace. Green means act or succeed. Blue marks a link, current selection or focus. Pending work and errors use the stronger attention and danger ink values on light surfaces. The dark rule is lighter for boundary contrast. Keep titles neutral; a cover supplies its own color. No decorative gradients, shadows or glass.

## Typography

The chosen Square cut of Geist Pixel marks the start of each shelf and the reader's place. The custom wordmark is drawn, not typeset. Use bundled Geist for prose and dense controls. Use DirectWrite fallback for missing characters, including Yu Gothic UI, Microsoft YaHei UI, Malgun Gothic and Segoe UI Emoji when installed. Bundled Noto Sans CJK SC covers missing Chinese, Japanese, Korean and Cyrillic glyphs on a clean installation. Never force all caps or squeeze titles to fit.

## Layout

Build on a four-pixel rhythm. Use 8 within a control group, 12 inside rows, 16 at compact edges, 20 between covers, 24 between shelves and 32 at wide edges. Count progress separately from the title so changing digits cannot shift a cover.

## Elevation & Depth

The stage carries books. The rail uses surface, tool regions use surface 1, and floating panels use surface 2 with a rule. A book needs no enclosing card.

## Shapes

Covers are square-cornered, controls have 4px corners and detached panels have 8px corners. Permanent panels meet directly.

## Motion

Press changes tone on the input event. A temporary layer enters in 140 ms and exits in 100 ms. A 220 ms cover lift connects its slot to the detail page. Reverse on return, restoring the same item and scroll. Disable travel and fades under reduced motion. Do not animate idle pages.

## Icons

One 24-unit outline family, two-unit stroke and rounded terminals. Render at 16 beside text, 20 in the rail, 24 for solitary controls. The mark is not an action icon.

## Mark

[Master and variants](apps/desktop/assets/brand/README.md) · [size proof](docs/design/identity.png). Four offset panels leave the K unprinted. Keep a quarter symbol of clear space, a 16px minimum symbol and a 96px minimum lockup. Use ink and forest on light, mint and light ink on dark, black on white for monochrome. Never stretch, outline or close the gutters.

## Components

A shelf consists of a heading followed by aligned covers, title, source and reading position. In Discover, one category selector sits beside the search field. Its closed state names the only selection or shows the count. Use checkmarks and text, not color alone. Keep the count and choices visible while the menu is open. A transfer row puts action next to progress. A page appears without the library rail. See [native states](apps/desktop/DESIGN.md#components).

## Content

Use sentence case and verbs. Say “Remove from Library” when the ZIP stays. Reserve “Delete file” for an explicitly confirmed disk operation. Name a failed source and keep the others available.

## Touchpoints

Use the lockup in the expanded rail, first launch and About. Use the symbol in the collapsed rail and the application icon in the executable, helper and installer. Center the launcher mark on transparency. Its visible width is 104px on a 128px canvas, with equal margins rounded to whole pixels at each size. Keep one pixel clear on all four sides of the 16px icon. This inset applies only to launcher artwork.

## Accessibility

Text needs 4.5:1, required boundaries and focus 3:1. Use a visible 2px focus edge independent of selection. Keep a name and shortcut with each icon action. Verify native text composition, keyboard-only recovery and zoom before claiming access.

## Verification

B1: native token drift and contrast tests. B2–B5: [case matrix](docs/FEATURE-MATRIX.md) and [acceptance results](docs/ACCEPTANCE.md). Stitch exports are references only.

## Maintenance

Record the decision here first. Change both contracts and consumers in the same change, run strict lint on both files and the locked drift test, then inspect affected renders. Revision 1 keeps the approved Studio Core roles and follows the requested Koma identity and Pixel typography instead of copying another product's wordmark.
