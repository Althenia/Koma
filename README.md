# Koma

A Windows x64 gallery library and reader built with Rust and GPUI.

## Build on Windows

Install stable Rust with the MSVC x64 toolchain, Visual Studio C++ Build Tools with the Windows SDK including FXC, .NET Framework 4.8 and Edge WebView2 Runtime. From the repository root run the following in PowerShell.

```powershell
rustup component add rustfmt clippy
./scripts/windows.ps1
```

Extract `target/Koma-x64.zip` and run `koma-desktop.exe` with the adjacent `login` folder. The script builds a separate C# WebView2 sign-in window from source with the Windows framework compiler and verifies the Microsoft SDK download by SHA-256. The rest of the app is Rust with no Python dependency.

## Use

Discover accepts a title, artist, language, or tag suggestion. Pick `+` or `−`, or use Up/Down with Enter or Shift+Enter. Backspace on an empty input removes the last chip. Click Search to query selected sources (E-Hentai, ExHentai, nhentai) with interleaved results and per-source status.

Select a result for details, clickable tags, page previews, library actions, reading, or downloading. In the reader use Left/Right, Home/End, `r` (RTL/LTR), `s` (single/two-page spread), `f` (page/width fit), or the page scrubber. `Ctrl+F` focuses search, `Ctrl+K` opens command navigation, and `Ctrl+1`–`Ctrl+8` jump between views.

Settings controls light/dark appearance, WebP-to-PNG conversion for new ZIP downloads, and provider sign-in. Sign in once keeps the session in process memory; Sign in and remember stores it in Windows Credential Manager.

Library metadata, history, progress, settings, and saved searches are stored as JSON under `%LOCALAPPDATA%\Koma`. Completed ZIPs in `%LOCALAPPDATA%\Koma\Downloads` open offline, including covers. Downloads run up to two concurrently; Pause stops at page boundaries, Cancel removes incomplete `.part` files, and completed archives are never overwritten.

## Development

- `apps/desktop` — GPUI desktop presentation and Windows WebView2 sign-in helper.
- `crates/domain` — typed queries, alias ranking, local filtering/sorting, interleaving, and reader pagination.
- `crates/provider` — HTTP requests, Windows Credential Manager sessions, HTML/API parsing, bounded image validation, and ZIP archive export.
- `docs/prototype.html` — original interaction reference (unused by production code).
- `docs/ACCEPTANCE.md` — verification record and remaining Windows-host checks.

Run `cargo test --locked -p koma-domain -p koma-provider` on macOS or Linux for portable tests. Run `cargo run --locked -p koma-provider --example verify_public` for opt-in live public provider checks.

The text input adapts the GPUI 0.3.0 input example under Apache 2.0 (`docs/GPUI-LICENSE`).
