# Koma

[![Releases](https://img.shields.io/github/v/release/Althenia/Koma?include_prereleases&style=flat&color=73E3BD)](https://github.com/Althenia/Koma/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](./LICENSE)
![Platforms](https://img.shields.io/badge/platforms-Windows%20x64%20%7C%20macOS%20arm64-73E3BD)

**A manga and doujinshi library and reader that runs on your own computer.** It searches ExHentai and nhentai, and reads the folders, ZIP and CBZ files you already have.

## Who it is for

Koma is for adult readers who keep their books on their own machine. ExHentai and nhentai carry adult material.

- Search each site with filters and page through the results.
- Import many folders at once and let Koma pick the covers.
- Download books and read them offline.
- Keep your library, reading places and passwords on your computer.

## Quick start

Download [Koma 0.4.0-beta.1](https://github.com/Althenia/Koma/releases/tag/v0.4.0-beta.1) for Windows x64 or Apple silicon. This is a pre-release. The Windows packages are unsigned and the Mac app is not notarized. See the [installation guide](docs/INSTALL-GUIDE.md).

| Do this | With |
| --- | --- |
| Add your own books | Ctrl+O (macOS: ⌘O), or drop folders on the window |
| Open ExHentai | Sign in with your E-Hentai account |
| Search nhentai | Open nhentai; no account needed |
| Find a command | Ctrl+K (macOS: ⌘K) |

Koma looks for new versions on GitHub and installs one after you press **Update**. An installed 0.3.0 is not offered a pre-release, so install 0.4.0-beta.1 by hand once.

## Documentation

| Page | Covers |
| --- | --- |
| [Installation](docs/INSTALL-GUIDE.md) | Download, install, upgrade, back up and remove |
| [Using Koma](docs/USING.md) | Places, import and shortcuts |
| [Release notes](docs/releases/README.md) | Changes by version |
| [Documentation index](docs/README.md) | Every page |

## Build from source

With Git and the Rust toolchain named in [CONTRIBUTING.md](./CONTRIBUTING.md), run `./scripts/macos.sh` on macOS or `.\scripts\windows.ps1` on Windows. Both write packages to `target`.

## License

Koma is licensed under the MIT License. See [LICENSE](./LICENSE) for the text and [NOTICE](./NOTICE) for the third-party software and fonts it includes.
