# Contributing to Koma

## Checkout

```sh
git clone https://github.com/Althenia/Koma.git
cd Koma
git worktree add -b fix-page-turn ../Koma-fix-page-turn origin/main
cd ../Koma-fix-page-turn
```

Work in a worktree on a named branch, at most three words joined by hyphens.

## Setup

| Tool | Needed for |
| --- | --- |
| Git and Rust 1.101 or later via rustup | Everything |
| Xcode command line tools, macOS 13 or later | macOS builds and `scripts/journeys` |
| Visual Studio C++ Build Tools with the Windows SDK including FXC, .NET Framework 4.8, Inno Setup 6 | Windows builds and packages |
| Python 3 | `scripts/coverage.py` and `scripts/journeys` |
| Python 3.13 and uv | Brand artwork |

```sh
rustup component add rustfmt clippy
cargo build --locked -p koma-desktop
```

## Where things live

| You want to change | Look in |
| --- | --- |
| Library, queries, reader rules and saved data | `crates/domain` |
| Sites, sign-in, downloads and import | `crates/provider` |
| Screens and controls | `apps/desktop/src/ui` |
| Shell, theme, places and drawing helpers | `apps/desktop/src` |
| Sign-in windows | `apps/desktop/SignIn.swift`, `apps/desktop/SignIn.cs` |
| Artwork and fonts | `apps/desktop/assets`, `scripts/brand.py` |
| Packaging and installer | `scripts`, `installer` |
| Patched Windows backend | `vendor/gpui_platform_windows` |
| Documentation | `docs` |

## Making a change

1. Confirm the reported behavior against the source.
2. Write a test for what a person can observe, and watch it fail.
3. Fix the cause everywhere it occurs. Remove what the change replaces.
4. Update the relevant pages in `docs` and record visible changes in the version’s release notes under `docs/releases/`.

## Checks

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
python3 -B scripts/coverage.py
python3 -B scripts/journeys --map-only
```

To press every control in a built macOS app, allow Accessibility and Screen Recording for the terminal, then run:

```sh
./scripts/macos.sh
python3 -B scripts/journeys --app target/Koma.app/Contents/MacOS/Koma --out target/journeys
```

After changing artwork, run:

```sh
uv run --no-project --with-requirements scripts/brand-requirements.txt python scripts/brand.py
uv run --no-project --with-requirements scripts/brand-requirements.txt python scripts/brand_test.py
```

Never put accounts, personal data or local paths in code, documentation or pictures. Use made-up titles.

## Releasing

Name the release files as [Release notes](docs/releases/README.md#files) lists them, or Koma will not offer the release.

## Commits

Write a short imperative subject that says what changes, such as `Add bulk import of folders`. Keep one change per commit, and open a pull request against `main`.
