# Koma 0.3.0

## Nocturne Folio interface

- Rebuilt the desktop interface around the Nocturne Folio dark theme and Washi Daylight light theme with WCAG AA contrast across surfaces, accent swatches, and all fifteen tag namespaces.
- Replaced pixel-style section headings with clean Geist typography, framed cover cards with corner language and page-count badges, and inline namespace-colored tag strips on Home, Library, and Discover cards.
- Grouped Book Detail tags into a two-column namespace table with one-click include (`+`) and exclude (`−`) controls and inline tag meaning hints.
- Updated the Reading Room HUD, Downloads studio, and Settings studio, replacing raw hex accent input with a ten-swatch curated accent grid.

## Guided search, autocomplete, and structured filters

- Kept free text strictly for the search query and saved search names. Replaced all other filter and jump text fields—language, namespace, page range, favorites range, upload age, gallery jump, preview page jump, reader page jump, and download repair page—with dropdowns, multi-select grids, segmented controls, presets, and numeric/date steppers.
- Added an empty-focus search helper with recent tags and starter suggestions alongside namespace-grouped tag autocomplete, quick-scope namespace pills, inline tag hints, keyboard shortcuts, and a live E-Hentai five-term budget hint.

## E-Hentai, ExHentai, nHentai, and local language filtering

- Added a universal multi-select Language and Language Status (`Any`, `Original`, `Translated`, `Rewrite`) filter across E-Hentai, ExHentai, nHentai, and local shelves.
- Compiled E-Hentai and ExHentai language filters with exact `$` tags, `~` OR syntax within E-Hentai's five-inclusion budget, automatic `f_sfl=on` so site-level excluded languages never silently drop results, pure-exclusion guards, and legacy untagged-Japanese fallback.
- Mapped `textless narrative` to `speechless` on nHentai, post-filtered multi-language nHentai queries cleanly, and rejected unsupported `Rewrite` status on nHentai before network requests.
