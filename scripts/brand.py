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
SIZES = (16, 20, 24, 32, 40, 48, 64, 128, 256)
STAGE = "#f8f9ff"
NIGHT = "#141a23"
INK = "#0b1c30"
MINT = "#6bdba8"
SHELL = "#1b8660"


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


def proof(art, icons):
    sheet = Image.new("RGB", (1600, 1120), STAGE)
    draw = ImageDraw.Draw(sheet)
    draw.rectangle((960, 0, 1599, 415), NIGHT)
    draw.rectangle((0, 416, 959, 703), NIGHT)
    draw.rectangle((960, 416, 1599, 703), "#ffffff")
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

    label(48, 752, "05   Windows icon")
    draw.text((1552, 752), "104 px mark on a 128 px canvas", INK, font=body, anchor="rt")
    place(icons[16].resize((224, 224), Image.Resampling.NEAREST), 160, 928)
    draw.text((160, 1072), "16 px at 14×", INK, font=bold, anchor="mm")
    draw.line((320, 816, 320, 1084), fill="#a8b4c8")
    for x, (size, image) in zip(
        (384, 488, 592, 696, 800, 904, 1024, 1176, 1424), icons.items(), strict=True
    ):
        place(image, x, 912)
        draw.text((x, 1072), str(size), INK, font=body, anchor="mm")
    PROOF.parent.mkdir(parents=True, exist_ok=True)
    sheet.save(PROOF)


def generate():
    ET.register_namespace("", "http://www.w3.org/2000/svg")
    master = MASTER.read_text(encoding="utf-8")
    art = {}
    for mode, colors in (
        ("light", None),
        ("dark", {"symbol": MINT, "wordmark": "#dce6f8"}),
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

    shell = vector(master, "symbol", {"symbol": SHELL})
    icons = {}
    for n in SIZES:
        inset = 1 if n == 16 else round(n * 3 / 32)
        image = Image.new("RGBA", (n, n))
        image.paste(render(shell, n - 2 * inset), (inset, inset))
        image.save(BRAND / f"koma-{n}.png")
        icons[n] = image
    icons[256].save(
        BRAND / "koma.ico",
        sizes=[(n, n) for n in SIZES],
        append_images=list(icons.values()),
    )
    proof(art, icons)
    desk = Image.open(ROOT / "docs/design/stitch/desk.jpg").convert("RGB")
    desk.thumbnail((920, 696))
    alpha = desk.getchannel("R").point(lambda r: max(0, min(255, (236 - r) * 1.16)))
    for name, color in (("desk", "#006948"), ("desk-dark", MINT)):
        drawing = Image.new("RGBA", desk.size, color)
        drawing.putalpha(alpha)
        drawing.save(ASSETS / f"{name}.png", optimize=True)


if __name__ == "__main__":
    generate()
