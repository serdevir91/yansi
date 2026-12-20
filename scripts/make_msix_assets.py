#!/usr/bin/env python3
"""Draw the Microsoft Store (MSIX) logos into packaging/msix/Assets from the Yansi icon design.

Run again only if the icon changes; the outputs are committed. Needs Pillow.
"""
from pathlib import Path
from PIL import Image

from make_icons import draw

OUT = Path(__file__).resolve().parent.parent / "packaging" / "msix" / "Assets"
OUT.mkdir(parents=True, exist_ok=True)


def square(name: str, base: int) -> None:
    for scale in (100, 200, 400):
        draw(base * scale // 100).save(OUT / f"{name}.scale-{scale}.png")
    draw(base).save(OUT / f"{name}.png")


def wide(w: int, h: int, path: Path) -> None:
    img = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    icon = draw(round(h * 0.8))
    img.alpha_composite(icon, ((w - icon.width) // 2, (h - icon.height) // 2))
    img.save(path)


square("Square150x150Logo", 150)
square("Square44x44Logo", 44)
square("StoreLogo", 50)
for t in (16, 24, 32, 48, 256):
    draw(t).save(OUT / f"Square44x44Logo.targetsize-{t}.png")
    draw(t).save(OUT / f"Square44x44Logo.targetsize-{t}_altform-unplated.png")
wide(310, 150, OUT / "Wide310x150Logo.png")
for scale in (100, 200, 400):
    wide(310 * scale // 100, 150 * scale // 100, OUT / f"Wide310x150Logo.scale-{scale}.png")
print("MSIX logos written to", OUT)
