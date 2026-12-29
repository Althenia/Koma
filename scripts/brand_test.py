from pathlib import Path
from unittest import TestCase, main
from xml.etree import ElementTree

from PIL import Image, ImageColor

ROOT = Path(__file__).resolve().parents[1]
BRAND = ROOT / "apps/desktop/assets/brand"
TILE = ImageColor.getrgb("#181922")
MINT = ImageColor.getrgb("#67d7a4")
PANELS = [(6.5, 13), (18.5, 6.5), (15.5, 18.5), (22, 18.5)]
GUTTERS = [(12, 6.5), (12, 13), (12, 18.5), (18.5, 12), (19, 18.5)]
WINDOWS = (16, 20, 24, 32, 40, 48, 64, 128, 256)
MACOS = (16, 32, 64, 128, 256, 512, 1024)


def box(image, paint):
    pixels = image.load()
    found = [
        (x, y)
        for y in range(image.height)
        for x in range(image.width)
        if pixels[x, y] == (*paint, 255)
    ]
    xs, ys = zip(*found, strict=True)
    return min(xs), min(ys), max(xs) + 1, max(ys) + 1


def at(area, points):
    left, top, right, bottom = area
    return [
        (int(left + (x - 2) * (right - left) / 22), int(top + (y - 2) * (bottom - top) / 22))
        for x, y in points
    ]


class KomaIdentity(TestCase):
    def test_transparent_artwork(self):
        for name, dimensions in {
            "symbol": (512, 512),
            "wordmark": (1408, 400),
            "lockup": (2048, 512),
        }.items():
            masks = []
            for mode, trace, ink in (
                ("light", "#077c60", "#191927"),
                ("dark", "#67d7a4", "#f2f2fa"),
                ("mono", "#000000", "#000000"),
            ):
                with self.subTest(name=name, mode=mode):
                    path = BRAND / f"{name}-{mode}.svg"
                    vector = ElementTree.parse(path)
                    self.assertIsNone(vector.find(".//{*}text"))
                    self.assertIsNone(vector.find(".//{*}image"))
                    with Image.open(path.with_suffix(".png")) as art:
                        self.assertEqual(art.mode, "RGBA")
                        self.assertEqual(art.size, dimensions)
                        self.assertEqual(art.getchannel("A").getextrema(), (0, 255))
                        paints = {
                            rgb[:3] for n, rgb in art.getcolors(4096) if rgb[3] == 255
                        }
                        expected = {
                            "symbol": [trace],
                            "wordmark": [ink],
                            "lockup": [trace, ink],
                        }
                        self.assertEqual(
                            paints, {ImageColor.getrgb(c) for c in expected[name]}
                        )
                        masks.append(art.getchannel("A").tobytes())
            self.assertEqual(len(set(masks)), 1)

    def test_symbol_is_the_mark_of_the_top_bar(self):
        with Image.open(BRAND / "symbol-dark.png") as art:
            area = (0, 0, *art.size)
            for point in at(area, PANELS):
                self.assertEqual(art.getpixel(point), (*MINT, 255))
            for point in at(area, GUTTERS):
                self.assertEqual(art.getpixel(point)[3], 0)

    def check_icon(self, icon, tile):
        size = icon.width
        self.assertEqual((icon.mode, icon.size), ("RGBA", (size, size)))
        self.assertEqual(icon.getchannel("A").getbbox(), tile)
        for x in (tile[0], tile[2] - 1):
            for y in (tile[1], tile[3] - 1):
                self.assertLess(icon.getpixel((x, y))[3], 128)
        mark = box(icon, MINT)
        left, top, right, bottom = mark
        self.assertEqual(right - left, bottom - top)
        self.assertEqual((left, top), (size - right, size - bottom))
        self.assertGreaterEqual(right - left, (tile[2] - tile[0]) * 0.65)
        for point in at(mark, PANELS):
            self.assertEqual(icon.getpixel(point), (*MINT, 255))
        for point in at(mark, GUTTERS):
            self.assertEqual(icon.getpixel(point), (*TILE, 255))
        paints = {paint for _, paint in icon.crop(mark).getcolors(size * size)}
        self.assertEqual(paints, {(*MINT, 255), (*TILE, 255)})

    def test_windows_icon_fills_every_size(self):
        with Image.open(BRAND / "koma.ico") as icon:
            self.assertEqual(icon.ico.sizes(), {(n, n) for n in WINDOWS})
            for n in WINDOWS:
                with self.subTest(size=n), Image.open(BRAND / f"koma-{n}.png") as png:
                    self.check_icon(png, (0, 0, n, n))
                    self.assertEqual(icon.ico.getimage((n, n)).tobytes(), png.tobytes())

    def test_macos_icon_keeps_the_dock_margin(self):
        margins = {16: 1, 32: 3, 64: 6, 128: 12, 256: 25, 512: 50, 1024: 100}
        for n in MACOS:
            with self.subTest(size=n), Image.open(BRAND / f"koma-mac-{n}.png") as png:
                edge = n - margins[n]
                self.assertEqual(png.width, n)
                self.check_icon(png, (margins[n], margins[n], edge, edge))


if __name__ == "__main__":
    main()
