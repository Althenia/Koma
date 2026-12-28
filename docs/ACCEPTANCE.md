# Acceptance record

## Scope and design

Windows x64 only. Use the Studio Core color roles from Althenia/YQuery DESIGN.md and app/DESIGN.md, the navigation shortcuts of Althenia/YForge, and the apps/crates layout and boundaries in Althenia/ycoding-rust. Preserve keyboard interaction, compact spacing and distinct light and dark selection states. The current rail, typography, palette, focus states and reader layout need visual review on Windows against those references. JHenTai is a feature reference.

## Cloud evidence

- The Rust 2024 workspace passed formatting, a locked Windows MSVC target check and Windows-target Clippy across all targets with warnings denied. Cross-checking on Linux cannot prove Windows linking or rendering. GPUI's cross-host debug shader placeholders are unsuitable for distribution.
- Five portable tests passed. They cover translations, duplicate toggles, gallery parsing, media host rejection and incomplete offline ZIPs.
- A live Rust run returned 25 tagged listings with page counts from each public source. It decoded covers and every page of two short ZIP downloads. Two nhentai pages were PNG and three E-Hentai pages remained WebP. Duplicate archive creation was rejected. This did not exercise ExHentai.
- The C# helper compiled separately against .NET Framework 4.8 reference assemblies. No real user login, Windows credential persistence or live refresh has been verified. The WebView2 integration assumes current provider pages and login response formats.

## Required Windows verification

1. Run scripts/windows.ps1 on the pushed commit. Verify the ZIP extracts and starts on a clean Windows user profile. Run on Windows with native shaders. Check high DPI and keyboard focus.
2. Compare every reachable state with docs/prototype.html. Review navigation, saved filter labels, library covers after restart, sorting, search suggestion ranking, source-specific aliases, source count/error feedback, command navigation, loading states, previews, reader spread boundaries, seek controls and resizing. Close any parity gaps. The current jump control uses four-page preview batches instead of the prototype slider. Suggestions start with a small seed set and learn from results. The demo book catalog was omitted.
3. Exercise inactive, unauthorized, expired, offline and partially available providers. Verify credentials never cross origins or reach logs. Use only authorized provider accounts. Check private WebView2 challenges, canceled login, session-only behavior, remember/restart, revocation, forget and refresh races. Never record secrets or private gallery content.
4. Check favorites, read later, history, progress and saved searches after restart. Exercise concurrent transfers, pause, resume, cancellation during the last page, retry, damaged responses, disk errors, duplicate titles, PNG on/off, offline reopen, and safe handling of oversized images. Verify ZIP contents and cleanup. Bound image caches and worker count before release.
5. Report observed outcomes separately from static checks. Do not publish or tag a release without explicit authorization.
