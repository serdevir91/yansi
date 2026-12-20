#!/usr/bin/env python3
"""Draw the Yansi icon (same design as the Android launcher icon) into assets/.

Outputs: yansi.ico (Windows exe + installer), icon-256.png, icon-64.rgba (raw RGBA for the
window icon). Needs Pillow. Run again only if the design changes; the outputs are committed.
"""
from pathlib import Path
from PIL import Image, ImageDraw

BG, ACCENT, WHITE = (0x15, 0x17, 0x1C, 255), (0x4C, 0x8D, 0xFF, 255), (255, 255, 255, 255)
OUT = Path(__file__).resolve().parent.parent / "assets"


def draw(size: int) -> Image.Image:
    k = 4  # supersample
    s = size * k / 108.0
    img = Image.new("RGBA", (size * k, size * k), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    S = lambda *v: [round(x * s) for x in v]
    d.rounded_rectangle(S(0, 0, 108, 108), radius=round(22 * s), fill=BG)
    d.rounded_rectangle(S(16, 28, 92, 76), radius=round(6 * s), fill=ACCENT)
    d.rectangle(S(24, 34, 84, 68), fill=BG)
    d.polygon([tuple(S(47, 40)), tuple(S(63, 51)), tuple(S(47, 62))], fill=WHITE)
    d.rectangle(S(48, 76, 60, 82), fill=ACCENT)
    d.rectangle(S(38, 82, 70, 86), fill=ACCENT)
    return img.resize((size, size), Image.LANCZOS)


if __name__ == "__main__":
    OUT.mkdir(exist_ok=True)
    big = draw(256)
    big.save(OUT / "icon-256.png")
    big.save(OUT / "yansi.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
    (OUT / "icon-64.rgba").write_bytes(draw(64).tobytes())
    print("icons written to", OUT)
