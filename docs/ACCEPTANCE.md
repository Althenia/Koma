---
type: Analysis
title: Koma 0.2.0 acceptance
description: Local results for the Windows x64 candidate and the remaining release checks.
status: draft
generated: {by: ycoding, at: "2026-12-28T11:29:50Z"}
verified: []
sources:
  - {id: tests, resource: 'repo:///docs/verification/tests.csv', title: Distinct tests by platform}
  - {id: matrix, resource: 'repo:///docs/FEATURE-MATRIX.md', title: Desktop and provider scenarios}
  - {id: inventory, resource: 'repo:///docs/coverage/README.md', title: Implementation and simulation scope}
  - {id: categories, resource: 'repo:///docs/verification/categories.jpg', title: Direct3D category search with synthetic responses}
  - {id: frames, resource: 'repo:///docs/verification/display.csv', title: Reference captures}
  - {id: stress, resource: 'repo:///docs/verification/large-library.csv', title: Host memory samples}
  - {id: login, resource: 'repo:///docs/verification/helper.csv', title: Missing WebView2 recovery}
  - {id: icons, resource: 'repo:///scripts/brand_test.py', title: Icon bounds and transparency}
  - {id: window, resource: 'repo:///apps/desktop/src/ui/platform.rs', title: Caption and Alt+Tab icons}
  - {id: package, resource: 'repo:///scripts/package_test.ps1', title: Package integrity checks}
---

# Koma 0.2.0 · Windows x64

Not ready for public release. This unsigned candidate lacks Windows desktop and live account verification. The [coverage index](coverage/README.md) maps 547 behaviors to code. It records 59 simulated passes. Two of 79 [acceptance scenarios](FEATURE-MATRIX.md) have complete evidence under Wine. Neither count measures Windows release readiness.[^inventory][^matrix]

Base: `d7d885b4b37dafb257be755f3333a99287f29b78`. `target/SHA256SUMS.txt` identifies `Koma-x64.zip`, `Koma-Setup-0.2.0-x64.exe` and the CycloneDX inventory. Open `target/verification/README.md` for build-specific evidence. Earlier renders are under `target/verification/reference/`.[^package]

## Verification

| Result | Evidence and limits |
|---|---|
| Passed | Formatting, locked MSVC workspace check, Clippy with warnings denied, both design lints and the coverage link check. [Rust tests](verification/tests.csv): 236/236 on macOS ARM64, 241/241 targeting Windows x64 under Wine. Two child reports repeated one test.[^tests] |
| Passed under Wine | `scripts/windows.ps1` built and checked the 12-file ZIP, executable resources, version and installer. Install, repair, simulated upgrade, downgrade refusal, uninstall and reinstall preserved data. [Offline restart](verification/restart.jpg) reopened page 3.[^package] |
| Passed with synthetic data | [First visit](verification/sources.jpg) opened Discover and Sources without adding books, history or jobs. [Retry](verification/recovery.jpg) loaded the restored first page with one history entry and no download. [Page 7](verification/directions.jpg) stood alone. [Downloads and titles](verification/layouts.jpg) used saved records. [Mixed search](verification/queries.jpg) used a separate test build, not live responses.[^matrix] |
| Passed without WebView2 | [24/24 helper checks](verification/helper.csv) under Wine Mono showed [recovery](verification/signin.jpg) with empty output on close or parent disconnect.[^login] |
| Diagnostic only | [5,000 local entries](verification/large-library.jpg), ten navigation cycles. Back restored identical pixels. The [46 samples](verification/large-library.csv) reached 262,084 KiB of host RSS. Wine took 6.9 seconds to show the window. Windows performance remains unmeasured.[^stress] |
| Failed, corrected | All nine launcher frames filled the canvas. The [new mark](design/identity.png) spans 104 of 128 px. All nine assertions passed unchanged. The window loads icons separately. An in-process test measured 14 of 16 and 26 of 32 px.[^icons][^window] |
| Failed diagnostics | Wine 11.23 [reuses the large resource](https://github.com/wine-mirror/wine/blob/wine-11.23/dlls/user32/exticon.c#L505-L527) for paired extraction, producing 12 instead of 14 px. It [rejects cross-process icon messages](https://github.com/wine-mirror/wine/blob/wine-11.23/dlls/win32u/message.c#L962-L975). Neither result is a Windows shell pass. |
| Blocked | Windows graphics, taskbar, Alt+Tab, focus, IME, system motion settings, installed upgrade, Credential Manager, WebView2 login and the [Windows performance limits](../apps/desktop/DESIGN.md#performance-targets).[^matrix] |
| Not run | Live discovery, separate E-Hentai/ExHentai entitlements with one cookie, nhentai refresh, remote mutations and concurrent live transfers. |
| Skipped | Signing, hosted CI, upload and publication. |

## Discover categories

In the [provider fixtures](verification/tests.csv), Manga or Artist CG should return books 1, 2 and 7 on nhentai. The old validator rejected categories with the forum-only options before it read a single book. The same assertions now pass. Koma uses resolved category tags on nhentai and gallery metadata on E-Hentai and ExHentai.[^tests]

With the same [synthetic search](verification/categories.jpg), All showed six books. Manga showed two, Manga or Doujinshi four, and Doujinshi two. Clearing the last selection restored the original screen. The host capture resampled the covers, so the exact pixel comparison used the Direct3D frames before presentation. The covers and captions matched after moving columns. [Compare with Stitch](verification/category-comparison.jpg).[^categories]

## Display evidence

Three of eight initial runs completed. Four timed out waiting for a window. The fifth incomplete run lost the capture target even though the app exited normally. The three complete runs supplied 99 frames. Eight replacement runs supplied 201. The [300 distinct reference frames](verification/display.csv) cover 11 views × 3 sizes × 2 themes × 4 scales, plus 36 boundary and rail checks. Wine used a borderless diagnostic window for the 22 largest frames and ran without DirectComposition. These are client captures, not Windows shell checks.[^frames]

Reference ZIP before the launcher change: `ba41ea50db0e09f59ad6f09374f0104dfc75acf591f9e3498c919b29abccbeea`.

| Logical client | Light | Dark |
|---|---|---|
| 640 × 360 | [Light](verification/640x360-light.jpg) | [Dark](verification/640x360-dark.jpg) |
| 1366 × 768 | [Light](verification/1366x768-light.jpg) | [Dark](verification/1366x768-dark.jpg) |
| 1920 × 1080 | [Light](verification/1920x1080-light.jpg) | [Dark](verification/1920x1080-dark.jpg) |

[Breakpoints](verification/breakpoints.jpg) · [Scaling](verification/scaling.jpg) · [Stitch references](design/README.md) compared with [first launch](verification/first-launch.jpg), [Home](verification/home.jpg), [Discover fixture](verification/discover.jpg), [Reader](verification/reader.jpg), [Grid](verification/grid.jpg), [Gallery](verification/gallery.jpg) and [List](verification/list.jpg).

[^tests]: Platform columns identify checks not run on the other host.
[^matrix]: [Remaining scenarios](FEATURE-MATRIX.md) and [Windows desktop check](../README.md#desktop-check).
[^inventory]: [Provider evidence](coverage/Providers.csv) separates simulated, Windows and live outcomes.
[^categories]: Separate Windows test build using offline responses. The distributed ZIP contains no sample books or simulated providers.
[^frames]: Each row records dimensions, DPI, launch and PNG digest.
[^stress]: RSS belongs to the macOS process hosting the window.
[^login]: The helper probe checked the visible lifetime, exit code and output size.
[^icons]: [Artwork tests](../scripts/brand_test.py) compare every PNG and ICO frame.
[^window]: [Window behavior](../apps/desktop/src/ui/platform.rs) uses Windows display metrics.
[^package]: [Package checks](../scripts/package_test.ps1) run before staging the files.
