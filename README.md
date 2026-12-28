# Koma

---

Koma is a native Windows x64 gallery library and reader. Version 0.2.0 is an unsigned candidate. See [verification results](docs/ACCEPTANCE.md), [Open Shelf](docs/design/README.md) and the [design system](DESIGN.md).

## Prerequisites

On Windows 10 or 11 x64, install Git, Rust 1.101 or later via rustup (x64 MSVC), Visual Studio C++ Build Tools with the Windows SDK including FXC, .NET Framework 4.8 and Inno Setup 6. Cargo and the WebView2 SDK download need network access. In-app sign-in requires Microsoft Edge WebView2 Runtime.

## Configuration

Local reading needs no account. Sign in under Settings → Sources. E-Hentai and ExHentai share a forum cookie, but each site decides access. nhentai uses separate tokens. Enter credentials only in the private provider window.

**Sign in for this session** replaces a saved session with a memory-only one until exit. **Remember on this PC** stores the session in Windows Credential Manager. Signing out of the shared account clears both sites locally. For nhentai, Koma also requests remote logout.

## Build and run

In PowerShell at the repository root:

```powershell
rustup component add rustfmt clippy
.\scripts\windows.ps1
```

Extract `target\Koma-x64.zip` (or check `CARGO_TARGET_DIR`) and launch `Koma.exe` beside `login` and `docs`.

In Settings → Storage, add an image folder, ZIP or CBZ. Open the book in Library. In Discover, choose **Category** beside the search field. It starts at **All**. Pick Manga and Doujinshi to see either category on nhentai and ExHentai. Add a title or tags if you like, then choose **Search**. To keep your terms and clear the category filter, choose **All** or uncheck the last category.

From the extracted folder, run `.\Koma.exe --gallery "URL"` with a supported HTTPS gallery address (`-g` or `--gallery=URL`). `--version` or `-V` prints version, commit and target. Without a console, choose a fresh filename:

```powershell
Start-Process .\Koma.exe -ArgumentList '--version-file','version.txt' -Wait
Get-Content .\version.txt
```

## Default shortcuts

| Keys | Action |
| --- | --- |
| Ctrl+1 through Ctrl+8 | Home, Discover, Library, Downloads, History, Favorites, Read later, Settings |
| Ctrl+K/Ctrl+F/Ctrl+B/F11 | Commands/search/toggle sidebar/full screen |
| Alt+Left/Ctrl+Shift+F | Back/quick searches |
| Ctrl+L | Open a copied gallery or page link |
| Ctrl+Shift+R in Storage | Reset Downloads to its default folder |
| Ctrl+Shift+I in Storage or Maintenance | Clear cached images without deleting books |
| ↑ or ↓, then Enter or Shift+Enter | Select a tag, then include or exclude it |
| Backspace in empty search | Remove the last tag |
| Enter on a book, then Enter again | Open details, then read or resume |
| Space on a book | Read or resume directly |
| ←/→, Page Up/Page Down | Directional turns/reading order |
| Home/End/G/T | First page/last page/jump/thumbnails |
| R/S/F/M | Reverse direction/toggle spread/change fit/reader options |
| O or Shift+F10 | Page actions |
| =/-/0 | Zoom in/out/reset |
| I/P/U/Esc | Toggle controls/autoplay/retry visible pages/dismiss or go back |

## Desktop check

Use a clean test account on an interactive x64 Windows desktop with Windows Graphics Capture and an NTFS temporary directory. Install per user without launching Koma. No Koma profile or saved accounts may exist. From the repository root in 64-bit PowerShell, choose a new local output folder:

```powershell
.\scripts\desktop_test.ps1 -Koma "$env:LOCALAPPDATA\Programs\Koma\Koma.exe" -OutputDirectory .\desktop-renders
```

The check captures PNGs and measures a 5,000-book library. Do not sign in or change live provider data.

## Troubleshooting

Close Koma before restoring `library.json`. See [installation and recovery](docs/INSTALL-GUIDE.md) and [third-party notices](docs/LICENSES.md).
