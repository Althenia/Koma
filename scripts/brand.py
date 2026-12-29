from io import BytesIO
from pathlib import Path
from xml.etree import ElementTree as ET

from PIL import Image, ImageDraw, ImageFont
from resvg_py import svg_to_bytes

ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "apps/desktop/assets"
BRAND = ASSETS / "brand"
FONTS = ASSETS / "fonts"
PROOF = ROOT / "docs/design/identity.png"
MASTER = BRAND / "lockup-light.svg"
WINDOWS = (16, 20, 24, 32, 40, 48, 64, 128, 256)
MACOS = (16, 32, 64, 128, 256, 512, 1024)
STAGE = "#f3f3f9"
NIGHT = "#0d0e13"
INK = "#191927"
MINT = "#67d7a4"
TILE = "#181922"


def vector(master, role, colors):
    svg = ET.fromstring(master)
    if role == "symbol":
        svg.set("viewBox", "0 0 64 64")
    elif role == "wordmark":
        svg.set("viewBox", "80 7 176 50")
    for group in svg.findall("{*}g"):
        key = group.attrib["id"]
        if role not in ("lockup", key):
            svg.remove(group)
        elif colors:
            group.set("fill", colors[key])
    ET.indent(svg)
    return ET.tostring(svg, encoding="unicode") + "\n"


def render(svg, width):
    png = svg_to_bytes(svg_string=svg, width=width, skip_system_fonts=True)
    return Image.open(BytesIO(png)).convert("RGBA")


def panels(side):
    gutter = max(1, round(side * 2 / 22))
    first = round(side * 9 / 22)
    foot = round(side * 5 / 22)
    second = first + gutter
    return [
        (0, 0, first, side),
        (second, 0, side, first),
        (second, second, second + foot, side),
        (second + foot + gutter, second, side, side),
    ]


def launcher(size, margin):
    side = size - 2 * margin
    scale = 8
    mask = Image.new("L", (side * scale, side * scale))
    ImageDraw.Draw(mask).rounded_rectangle(
        (0, 0, side * scale - 1, side * scale - 1), round(side * scale * 0.225), 255
    )
    mask = mask.resize((side, side), Image.Resampling.BOX)
    icon = Image.new("RGBA", (size, size), TILE)
    alpha = Image.new("L", icon.size)
    alpha.paste(mask, (margin, margin))
    icon.putalpha(alpha)
    draw = ImageDraw.Draw(icon)
    inset = margin + round(side * 5 / 32)
    for left, top, right, bottom in panels(size - 2 * inset):
        draw.rectangle(
            (inset + left, inset + top, inset + right - 1, inset + bottom - 1), MINT
        )
    return icon


def proof(art, windows, macos):
    sheet = Image.new("RGB", (1600, 1536), STAGE)
    draw = ImageDraw.Draw(sheet)
    draw.rectangle((960, 0, 1599, 415), NIGHT)
    draw.rectangle((0, 416, 959, 703), NIGHT)
    draw.rectangle((960, 416, 1599, 703), "#ffffff")
    draw.rectangle((0, 1120, 1599, 1535), NIGHT)
    pixel = ImageFont.truetype(FONTS / "GeistPixelSquare.ttf", 24)
    body = ImageFont.truetype(FONTS / "Geist-Regular.ttf", 19)
    bold = ImageFont.truetype(FONTS / "Geist-SemiBold.ttf", 19)

    def place(image, x, y):
        sheet.paste(image, (x - image.width // 2, y - image.height // 2), image)

    def label(x, y, text, color=INK):
        draw.text((x, y), text, color, font=pixel, anchor="lt")

    label(48, 40, "01   Light")
    label(1008, 40, "02   Compact", MINT)
    label(48, 456, "03   Dark", MINT)
    label(1008, 456, "04   Monochrome", "#000000")
    place(render(art["lockup-light"], 768), 480, 224)
    place(render(art["symbol-dark"], 240), 1280, 224)
    place(render(art["lockup-dark"], 512), 480, 576)
    place(render(art["lockup-mono"], 384), 1280, 576)

    for top, title, icons, columns, ink, line in (
        (
            704,
            "05   Windows icon",
            windows,
            (384, 488, 592, 696, 800, 904, 1024, 1176, 1424),
            INK,
            "#5f6177",
        ),
        (1120, "06   macOS icon", macos, (416, 576, 768, 1024, 1360), "#f2f2fa", "#8e91a6"),
    ):
        label(48, top + 48, title, ink)
        place(icons[16].resize((224, 224), Image.Resampling.NEAREST), 160, top + 224)
        draw.text((160, top + 368), "16 px at 14×", ink, font=bold, anchor="mm")
        draw.line((320, top + 112, 320, top + 380), fill=line)
        for x, (size, image) in zip(columns, icons.items(), strict=False):
            place(image, x, top + 208)
            draw.text((x, top + 368), str(size), ink, font=body, anchor="mm")
    PROOF.parent.mkdir(parents=True, exist_ok=True)
    sheet.save(PROOF)


def generate():
    ET.register_namespace("", "http://www.w3.org/2000/svg")
    master = MASTER.read_text(encoding="utf-8")
    art = {}
    for mode, colors in (
        ("light", None),
        ("dark", {"symbol": MINT, "wordmark": "#f2f2fa"}),
        ("mono", {"symbol": "#000000", "wordmark": "#000000"}),
    ):
        for role, width in [("lockup", 2048), ("symbol", 512), ("wordmark", 1408)]:
            name = f"{role}-{mode}"
            path = BRAND / f"{name}.svg"
            svg = master if path == MASTER else vector(master, role, colors)
            if path != MASTER:
                path.write_text(svg, encoding="utf-8", newline="\n")
            art[name] = svg
            render(svg, width).save(path.with_suffix(".png"))

    windows = {n: launcher(n, 0) for n in WINDOWS}
    macos = {n: launcher(n, n * 100 // 1024) for n in MACOS}
    for name, icons in (("koma", windows), ("koma-mac", macos)):
        for n, image in icons.items():
            image.save(BRAND / f"{name}-{n}.png")
    windows[256].save(
        BRAND / "koma.ico",
        sizes=[(n, n) for n in WINDOWS],
        append_images=list(windows.values()),
    )
    proof(art, windows, macos)


if __name__ == "__main__":
    generate()
