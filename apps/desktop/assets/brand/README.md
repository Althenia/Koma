# Koma artwork

Edit [lockup-light.svg](lockup-light.svg). The symbol is a comic page with four panels, the same mark the app shows in its top bar. The letters are hand-drawn paths. Keep the `symbol` and `wordmark` groups, the view box and the transparent gaps intact. Leave a quarter of the symbol width clear around the artwork.

| Use | File |
| --- | --- |
| Title bars and compact spaces, 16 px and up | `symbol-{light,dark,mono}.svg` |
| Name alone | `wordmark-{light,dark,mono}.svg` |
| Symbol with name, 96 px wide and up | `lockup-{light,dark,mono}.svg` |
| Windows app icon | `koma.ico` or `koma-{size}.png` |
| macOS app icon | `koma-mac-{size}.png`, packed by `scripts/macos.sh` |

Choose `light` for light surfaces, `dark` for dark surfaces and `mono` for black ink. Each SVG has a transparent PNG beside it. The app icon is the dark-surface mark in `#67d7a4` on a rounded `#181922` tile. The tile fills the canvas on Windows and keeps the usual Dock margin on macOS. `scripts/brand.py` draws the icon at each size on whole pixels, so the gaps stay open at 16 px. If you change the panels in the SVG, change `panels` in that script too.

## Regenerate

From the repository root with Python 3.13 and uv:

```sh
uv run --no-project --with-requirements scripts/brand-requirements.txt python scripts/brand.py
uv run --no-project --with-requirements scripts/brand-requirements.txt python scripts/brand_test.py
```

Open the [proof sheet](../../../../docs/design/identity.png) at 100% to compare native sizes with the enlarged 16 px icon.

[Geist v1.10.0](https://github.com/vercel/geist-font/releases/tag/v1.10.0) supplies Geist Pixel Square for display text and Geist Regular and SemiBold for supporting text. The files in `../fonts` are unmodified. `GeistPixel-Square.ttf` is stored as `GeistPixelSquare.ttf`. Keep the [SIL Open Font License](../fonts/OFL.txt) with the fonts.
