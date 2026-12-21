"""AI-style test images for the pixelize pipeline, made from the repo's own fixture art (so there
are no licensing questions), the way ai-art/scripts/synth_grid.py made them.

Run from the repo root:
    uv run --no-project --with numpy --with pillow python reference/make_pixelize_fixtures.py

Writes tests/fixtures/pixelize/*.png and manifest.json (which sprite, crop and factor each image
came from, so tests can check what was recovered).
"""

from __future__ import annotations

import json
import shutil
from pathlib import Path

import numpy as np
from PIL import Image, ImageFilter

ROOT = Path(__file__).resolve().parents[1]
ART = ROOT / "tests" / "fixtures" / "art"
OUT = ROOT / "tests" / "fixtures" / "pixelize"
BACKDROPS = [(250, 250, 250), (255, 0, 255), (0, 255, 0), (128, 0, 128), (0, 128, 128), (255, 255, 0)]
CHARS = "." + "123456789" + "abcdefghijklmnopqrstuvwxyz" + "ABCDEFGHIJKLMNOPQRSTUVWXYZ"


def hex_rgb(h: str) -> tuple[int, int, int]:
    return tuple(int(h[i:i + 2], 16) for i in (1, 3, 5))


def sprite_rgba(name: str, frame: int = 0, crop=None) -> np.ndarray:
    """One frame with its visible layers composited, as RGBA (cels are stored layer-major)."""
    d = json.loads((ART / f"{name}.json").read_text())
    pal = [hex_rgb(c) for c in d["palette"]]
    n = len(d["durations"])
    a = np.zeros((d["height"], d["width"], 4), np.uint8)
    for li, layer in enumerate(d["layers"]):
        if not layer.get("visible", True):
            continue
        for y, row in enumerate(d["cels"][li * n + frame]):
            for x, ch in enumerate(row):
                if ch != ".":
                    a[y, x] = (*pal[CHARS.index(ch) - 1], 255)
    if crop:
        x, y, w, h = crop
        a = a[y:y + h, x:x + w]
    return a


def fake(rgb: np.ndarray, f: float, seed: int) -> np.ndarray:
    """Smooth upscale by a non-integer factor, blur and noise: soft, uneven pseudo-pixels."""
    h, w, _ = rgb.shape
    im = Image.fromarray(rgb).resize((round(w * f), round(h * f)), Image.BICUBIC).filter(ImageFilter.GaussianBlur(0.8))
    rng = np.random.default_rng(seed)
    return np.clip(np.asarray(im).astype(int) + rng.integers(-10, 11, (im.height, im.width, 3)), 0, 255).astype(np.uint8)


def on_bg(rgba: np.ndarray, bg=(250, 250, 250)) -> np.ndarray:
    a = rgba[..., 3:4] / 255.0
    return (rgba[..., :3] * a + np.array(bg) * (1 - a)).round().astype(np.uint8)


def gradient(w: int, h: int, top=(196, 200, 214), bottom=(150, 156, 176)) -> np.ndarray:
    t = np.linspace(0, 1, h)[:, None, None]
    return (np.array(top) * (1 - t) + np.array(bottom) * t).repeat(w, 1).round().astype(np.uint8)


def paste(dst: np.ndarray, rgba_big: np.ndarray, x: int, y: int) -> None:
    h, w, _ = rgba_big.shape
    a = rgba_big[..., 3:4] / 255.0
    region = dst[y:y + h, x:x + w].astype(float)
    dst[y:y + h, x:x + w] = (rgba_big[..., :3] * a + region * (1 - a)).round().astype(np.uint8)


def smooth_rgba(rgba: np.ndarray, f: float) -> np.ndarray:
    """Upscale an RGBA sprite smoothly (premultiplied), like a flat illustration with soft edges."""
    h, w, _ = rgba.shape
    pre = rgba.astype(float)
    pre[..., :3] *= pre[..., 3:4] / 255.0
    size = (round(w * f), round(h * f))
    chans = [np.asarray(Image.fromarray(pre[..., c].round().astype(np.uint8)).resize(size, Image.BICUBIC).filter(ImageFilter.GaussianBlur(0.8)), float) for c in range(4)]
    a = np.clip(chans[3], 0, 255)
    rgb = np.stack([np.where(a > 0, np.clip(chans[c] * 255 / np.maximum(a, 1), 0, 255), 0) for c in range(3)], -1)
    return np.concatenate([rgb, a[..., None]], -1).round().astype(np.uint8)


def main() -> int:
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir(parents=True)
    manifest: dict = {"grid": [], "illustration": None, "sheet": None, "texture": None, "true_pixels": None}

    # Grid recovery (FINDINGS §6 tests): fake pixel art at x7.6, x10.7 and x11.3, PNG.
    for name, crop, f, seed in (("hero", None, 11.3, 1), ("hero", None, 7.6, 2), ("fantasy_terrain", (0, 0, 32, 32), 10.7, 3)):
        rgba = sprite_rgba(name, 0, crop)
        # A backdrop no sprite colour is near, so noise can't make them ambiguous.
        cols = rgba[rgba[..., 3] > 0][:, :3].astype(int)
        bg = max(BACKDROPS, key=lambda c: ((cols - np.array(c)) ** 2).sum(1).min())
        file = f"grid_{name}_{str(f).replace('.', '_')}.png"
        Image.fromarray(fake(on_bg(rgba, bg), f, seed)).save(OUT / file)
        manifest["grid"].append({"file": file, "sprite": name, "crop": crop, "factor": f, "bg": list(bg)})

    # Illustration: the hero, smooth x14 on a vertical gradient backdrop (keying a flat border fails).
    hero = smooth_rgba(sprite_rgba("hero"), 14.0)
    canvas = gradient(300, 280)
    paste(canvas, hero, (300 - hero.shape[1]) // 2, 30)
    Image.fromarray(canvas).save(OUT / "illustration_gradient.png")
    manifest["illustration"] = {"file": "illustration_gradient.png", "sprite": "hero"}

    # Sheet: four figures with wide gutters on one backdrop (a turnaround / walk sheet).
    figs = [sprite_rgba("hero"), sprite_rgba("slime", 0), sprite_rgba("slime", 1), sprite_rgba("hero")[:, ::-1]]
    big = [smooth_rgba(a, 6.0) for a in figs]
    sheet = gradient(4 * 130 + 20, 140, (236, 232, 240), (214, 208, 226))
    for i, b in enumerate(big):
        paste(sheet, b, 20 + i * 130, 140 - 12 - b.shape[0])
    Image.fromarray(sheet).save(OUT / "sheet_four.png")
    manifest["sheet"] = {"file": "sheet_four.png", "frames": 4}

    # Texture: grass tiles, smoothed and noised, for tile mode and ramp mapping.
    grass = on_bg(sprite_rgba("grass_tiles", 0, (0, 0, 48, 48)), (0, 0, 0))
    Image.fromarray(fake(grass, 5.0, 4)).save(OUT / "texture_grass.png")
    manifest["texture"] = {"file": "texture_grass.png"}

    # True pixels: the hero at exactly x4, transparent background (pixel-native service output).
    Image.fromarray(sprite_rgba("hero"), "RGBA").resize((64, 64), Image.NEAREST).save(OUT / "true_hero_x4.png")
    manifest["true_pixels"] = {"file": "true_hero_x4.png", "sprite": "hero", "factor": 4}

    (OUT / "manifest.json").write_text(json.dumps(manifest, indent=1))
    for p in sorted(OUT.glob("*.png")):
        print(p.name, Image.open(p).size, p.stat().st_size)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
