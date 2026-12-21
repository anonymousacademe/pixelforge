"""Golden data for the pixelize sketch-mode port.

Run from the repo root:
    uv run --frozen --project ../pixel_art_generator python reference/golden_pixelize.py

Draws synthetic sketches (ink on paper, coloured fills, paper grain, transparent PNGs, sizes over
the 768 px work limit), runs the Python `imaging.pixelize(mode="sketch")` on each and writes the
inputs (PNG) and expected sprites + notes into tests/golden_pixelize/.
"""

from __future__ import annotations

import json
import random
import shutil
from pathlib import Path

from PIL import Image, ImageDraw

from pixelforge import imaging

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "tests" / "golden_pixelize"
INK = (20, 20, 25)
PAPER = (238, 236, 230)


def sketch_img():  # the Python test suite's sketch
    im = Image.new("RGB", (600, 500), PAPER)
    d = ImageDraw.Draw(im)
    d.ellipse((150, 100, 450, 400), outline=INK, width=5)
    d.line((100, 450, 500, 60), fill=INK, width=4)
    d.rectangle((250, 250, 350, 330), fill=(15, 15, 20))
    return im


def coloured(size=(480, 400)):
    """Inked shapes with flat colour fills (a slime, a tree, a gem)."""
    im = Image.new("RGB", size, (250, 250, 248))
    d = ImageDraw.Draw(im)
    d.ellipse((40, 120, 220, 300), fill=(60, 140, 220), outline=INK, width=6)
    d.ellipse((90, 170, 120, 200), fill=(255, 255, 255), outline=INK, width=3)
    d.rectangle((300, 220, 340, 330), fill=(120, 70, 40), outline=INK, width=5)
    d.ellipse((240, 60, 400, 240), fill=(60, 170, 70), outline=INK, width=6)
    d.polygon([(120, 330), (160, 300), (200, 330), (160, 380)], fill=(220, 50, 80), outline=INK)
    d.line((20, 380, 460, 380), fill=INK, width=3)
    return im


def grainy(seed=7):
    """Pencil-ish sketch on grainy paper: thousands of colours, so median cut really cuts."""
    rnd = random.Random(seed)
    im = coloured((420, 360))
    px = im.load()
    for y in range(im.height):
        for x in range(im.width):
            r, g, b = px[x, y]
            n = rnd.randint(-9, 9)
            px[x, y] = (max(0, min(255, r + n)), max(0, min(255, g + n + rnd.randint(-3, 3))), max(0, min(255, b + n)))
    return im


def big():
    """Over the 768 px work size: exercises the box resize."""
    im = Image.new("RGB", (1300, 900), (245, 243, 236))
    d = ImageDraw.Draw(im)
    for i in range(6):
        d.ellipse((80 + i * 190, 200 + (i % 2) * 120, 260 + i * 190, 520 + (i % 2) * 120), outline=INK, width=9)
    d.rectangle((200, 650, 1100, 760), fill=(200, 120, 60), outline=INK, width=10)
    d.line((60, 80, 1240, 860), fill=INK, width=7)
    return im


def transparent():
    im = Image.new("RGBA", (300, 260), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    d.ellipse((30, 30, 270, 230), fill=(240, 200, 90, 255), outline=(10, 10, 10, 255), width=8)
    d.ellipse((60, 60, 120, 120), fill=(255, 255, 255, 160))  # half-transparent highlight
    d.line((150, 40, 150, 220), fill=(10, 10, 10, 255), width=6)
    return im


def gradient_bg():
    im = Image.new("RGB", (320, 240))
    im.putdata([(80 + x // 4, 90 + y // 4, 160) for y in range(240) for x in range(320)])
    d = ImageDraw.Draw(im)
    d.ellipse((90, 50, 230, 190), fill=(240, 240, 240), outline=INK, width=5)
    return im


ENDESGA = ["#be4a2f", "#d77643", "#ead4aa", "#e4a672", "#b86f50", "#733e39", "#3e2731", "#a22633",
           "#e43b44", "#f77622", "#feae34", "#fee761", "#63c74d", "#3e8948", "#265c42", "#193c3e",
           "#124e89", "#0099db", "#2ce8f5", "#ffffff", "#c0cbdc", "#8b9bb4", "#5a6988", "#3a4466",
           "#262b44", "#181425", "#ff0044", "#68386c", "#b55088", "#f6757a", "#e8b796", "#c28569"]

CASES = [
    ("sketch_w32", sketch_img, dict(width=32)),
    ("sketch_bw", sketch_img, dict(width=32, palette=["#000000", "#ffffff"])),
    ("sketch_h42", sketch_img, dict(height=42)),
    ("sketch_16x16", sketch_img, dict(width=16, height=16, outline="#101010")),
    ("sketch_keep", sketch_img, dict(width=20, background="keep")),
    ("coloured_24", coloured, dict(width=24, max_colors=8)),
    ("coloured_48_endesga", coloured, dict(width=48, palette=ENDESGA, outline="#181425")),
    ("coloured_64x48", coloured, dict(width=64, height=48, max_colors=6)),
    ("grainy_32", grainy, dict(width=32)),
    ("grainy_40_pal", grainy, dict(width=40, palette=ENDESGA)),
    ("grainy_few", grainy, dict(width=36, max_colors=4)),
    ("big_48", big, dict(width=48)),
    ("big_96x64", big, dict(width=96, height=64, max_colors=5, outline="#000000")),
    ("transparent_24", transparent, dict(width=24)),
    ("transparent_40_pal", transparent, dict(width=40, palette=["#101010", "#f0c050", "#ffffff", "#808080"])),
    ("gradient_remove", gradient_bg, dict(width=28, background="remove")),
]


def main() -> int:
    shutil.rmtree(OUT, ignore_errors=True)
    (OUT / "inputs").mkdir(parents=True)
    (OUT / "expected").mkdir(parents=True)
    manifest = []
    made: dict[str, str] = {}
    for name, make, opts in CASES:
        if make.__name__ not in made:
            p = f"inputs/{make.__name__}.png"
            make().save(OUT / p)
            made[make.__name__] = p
        img = Image.open(OUT / made[make.__name__])
        sprite, notes = imaging.pixelize(img, mode="sketch", name=name, **opts)
        lum = [imaging._luma(imaging.parse_hex(c)[:3]) for c in sprite.palette]
        if not opts.get("palette") and len(set(lum)) != len(lum):
            raise SystemExit(f"{name}: two colours with equal luma; Python's order is a set's, pick another case")
        (OUT / "expected" / f"{name}.json").write_text(json.dumps(sprite.to_dict(), indent=1))
        manifest.append({"name": name, "input": made[make.__name__], "options": opts, "notes": notes,
                         "expected": f"expected/{name}.json"})
        print(name, sprite.width, sprite.height, len(sprite.palette), notes)
    (OUT / "manifest.json").write_text(json.dumps(manifest, indent=1))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
