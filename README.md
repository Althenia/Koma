# Folio

A Windows x64 gallery library and reader built with Rust and GPUI. This is a development snapshot. The first Windows build and interactive acceptance run are pending.

## Build on Windows

Install stable Rust with the MSVC x64 toolchain, Visual Studio C++ Build Tools with the Windows SDK including FXC, .NET Framework 4.8 and Edge WebView2 Runtime. From the repository root run the following in PowerShell.

```powershell
rustup component add rustfmt clippy
./scripts/windows.ps1
```

Extract `target/Folio-x64.zip` and run `folio-desktop.exe` with the adjacent login folder. The script builds a separate C# WebView2 sign-in window from source with the Windows framework compiler. It verifies the Microsoft SDK download by SHA-256. The rest of the app uses Rust. There is no Python server, HTML renderer for the main UI, or Python build requirement.

## Use

Discover accepts a title or an artist, language or tag suggestion. Select + or −, or use the arrow keys followed by Enter or Shift+Enter. Click Search to send terms to selected providers. All sources includes E-Hentai, ExHentai and nhentai. Availability and sign-in requirements vary. Remote galleries can contain adult material. Only access and download authorized works.

Select a result for details, page previews, library actions, reading or downloading. Use Left and Right in the reader. Ctrl+F focuses Discover and Ctrl+K opens navigation. Settings controls appearance, PNG conversion for new ZIP downloads and provider sign-in. Sign in once keeps the new session in process memory and replaces a previous remembered session. Sign in and remember uses Windows Credential Manager.

The app saves library metadata, history, settings and saved searches in plain JSON under %LOCALAPPDATA%\Folio. ZIPs in its Downloads directory open offline. Quitting stops transfers. Pause is effective at page boundaries. Retry begins again. Completed archives are never silently replaced. Failed transfers can leave a .part file.

## Development

- `apps/desktop` holds the GPUI presentation and Windows sign-in helper.
- `crates/domain` owns typed queries, provider syntax and library state.
- `crates/provider` owns requests, credential storage, gallery parsing, reading and archive export.
- `docs/prototype.html` preserves the original interaction reference. It includes adult catalog metadata and can request remote covers. Its Python companion is intentionally absent. No production code loads it.
- `docs/ACCEPTANCE.md` records evidence and open work.

Run `cargo test --locked -p folio-domain -p folio-provider` on macOS or Linux for portable tests. The optional command `cargo run --locked -p folio-provider --example verify_public` contacts both public providers, downloads short galleries into a temporary directory and checks the archives. It is excluded from automated test execution.

The text input adapts the GPUI 0.3.0 input example under Apache 2.0. See docs/GPUI-LICENSE.
