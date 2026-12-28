# Acceptance record

## Scope and design

Windows x64 only. Uses the Studio Core light and dark color roles from `Althenia/YQuery` (`DESIGN.md` and `app/DESIGN.md`), keyboard navigation shortcuts (`Ctrl+K`, `Ctrl+F`, `Ctrl+1`–`Ctrl+8`, `Backspace` chip removal, reader keys), and the `apps/` + `crates/` workspace layout.

## Verified on macOS development host

- `cargo fmt --all -- --check` passed.
- `cargo check --workspace --all-targets --target x86_64-pc-windows-msvc --locked` passed.
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-msvc --locked -- -D warnings` passed.
- `cargo test --locked -p koma-domain -p koma-provider` passed (10/10 tests):
  - Domain: tag alias normalization and ranking, source-specific query compilation (`other:` vs `tag:`), saved-search labels, local library filtering/sorting/removal, round-robin result interleaving, and single/spread/RTL reader stepping.
  - Provider: E-Hentai listing parse, HTTPS host allowlist, bounded offline ZIP page and cover readback, WebP-to-PNG conversion on/off, duplicate title archive path isolation, duplicate archive rejection, last-page cancellation without partial `.zip` + `.part` cleanup, and per-site credential header isolation.
- Private repository `Althenia/Koma` created and verified `PRIVATE`, preserving initial commit `d74654b5337dccec69146d0a01235a5abcadc620`.

## Remaining Windows-host verification

GitHub Actions on `Althenia/Koma` could not start (`windows-2025` job rejected by GitHub Billing & plans: recent account payments failed / spending limit), and no Windows x64 host is attached to this Mac. Once GitHub Actions billing is restored or a Windows x64 MSVC host is available:

1. Run `./scripts/windows.ps1` (or re-run the `Windows` workflow) to compile native shaders, link `koma-desktop.exe`, compile `login/SignIn.exe` against .NET 4.8 + WebView2, and package `target/Koma-x64.zip`.
2. Extract `target/Koma-x64.zip` on a clean Windows profile and verify first launch, light/dark Studio Core rendering, high-DPI scaling, and keyboard focus.
3. Exercise live ExHentai and nhentai private WebView2 sign-in, session-only vs Windows Credential Manager persistence, refresh, check access, and forget.
4. Exercise live concurrent downloads, pause/resume/cancel/retry, and offline reopen after restart on Windows.
