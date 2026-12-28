from pathlib import Path
from unittest import TestCase, main
from xml.etree import ElementTree

from PIL import Image, ImageColor

ROOT = Path(__file__).resolve().parents[1]
BRAND = ROOT / "apps/desktop/assets/brand"


class KomaIdentity(TestCase):
    def test_transparent_artwork(self):
        for name, dimensions in {
            "symbol": (512, 512),
            "wordmark": (1408, 400),
            "lockup": (2048, 512),
        }.items():
            masks = []
            for mode, trace, ink in (
                ("light", "#006948", "#0b1c30"),
                ("dark", "#6bdba8", "#dce6f8"),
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

    def test_windows_sizes_and_gutter(self):
        margins = {16: 1, 20: 2, 24: 2, 32: 3, 40: 4, 48: 4, 64: 6, 128: 12, 256: 24}
        with Image.open(BRAND / "koma.ico") as icon:
            self.assertEqual(icon.ico.sizes(), {(n, n) for n in margins})
            for n, margin in margins.items():
                with self.subTest(size=n), Image.open(BRAND / f"koma-{n}.png") as png:
                    frame = icon.ico.getimage((n, n))
                    self.assertEqual(frame.mode, "RGBA")
                    self.assertEqual(frame.size, (n, n))
                    self.assertEqual(png.size, frame.size)
                    self.assertEqual(frame.tobytes(), png.tobytes())
                    alpha = frame.getchannel("A")
                    self.assertEqual(alpha.getextrema(), (0, 255))
                    self.assertEqual(alpha.getbbox(), (margin, margin, n - margin, n - margin))
                    side = n - 2 * margin
                    gutter = (margin + (side + 3) // 4, 0, margin + 3 * side // 8, n)
                    self.assertLess(gutter[0], gutter[2])
                    self.assertIsNone(alpha.crop(gutter).getbbox())
            mask = icon.ico.getimage((16, 16)).getchannel("A")
            for y, x in [(3, 10), (5, 8), (7, 6), (10, 8), (12, 10)]:
                self.assertLess(mask.getpixel((x, y)), 64)
                self.assertEqual(mask.getpixel((2, y)), 255)
                self.assertEqual(mask.getpixel((14, y)), 255)
            for y in (2, 13):
                self.assertEqual(mask.getpixel((7, y)), 255)


if __name__ == "__main__":
    main()
