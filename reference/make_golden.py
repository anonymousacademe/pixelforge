"""Render reference images with the Python pixelforge, for the Rust port to match pixel for pixel.

Usage (from this repo's root, with the Python project checked out next to it):
    uv run --project ../pixel_art_generator python reference/make_golden.py

Reads tests/fixtures/art, writes tests/golden/*.png and tests/golden/manifest.json.
Each manifest entry names what to render; the Rust test (crates/render/tests/golden.rs)
renders the same thing and compares every pixel.
"""

from __future__ import annotations

import json
import shutil
import sys
from pathlib import Path

from pixelforge import render, tiles
from pixelforge.model import Sprite

ROOT = Path(__file__).resolve().parents[1]
ART = ROOT / "tests" / "fixtures" / "art"
OUT = ROOT / "tests" / "golden"


def main() -> int:
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir(parents=True)
    manifest = []

    def save(img, file: str, **case) -> None:
        img.save(OUT / file)
        manifest.append({"file": file, **case})

    sprites = {p.stem: Sprite.load(p) for p in sorted(ART.glob("*.json"))}
    for name, s in sprites.items():
        for f in range(s.frame_count):
            save(render.composite(s, f), f"sprite_{name}_f{f}.png", kind="sprite", name=name, frame=f)

    for p in sorted((ART / "maps").glob("*.json")):
        m = tiles.Tilemap.load(p)
        ts = sprites[m.tileset]
        for top in range(m.level_count):
            save(tiles.render_map(m, ts, render.composite, top_level=top),
                 f"map_{m.name}_top{top}.png", kind="map", name=m.name, top_level=top)

    (OUT / "manifest.json").write_text(json.dumps(manifest, indent=1))
    print(f"{len(manifest)} reference images in {OUT}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
