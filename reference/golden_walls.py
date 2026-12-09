"""Reference outputs for the Rust port of iso.py and the wall-set code of tiles.py.

Usage (from this repo's root):
    uv run --project ../pixel_art_generator python reference/golden_walls.py

Reads tests/fixtures/art (never writes there), writes tests/golden_walls/:
  iso.json        geometry, patterns and painting into blank cels (crates/core/tests/walls.rs)
  wallsets.json   generate_wall_set cases: input sprite (or fixture name), arguments, expected sprite
  maps.json       retile_walls / interior_cells / cutaway_layers / retile_slabs on maps
  render.json + render_*.png   isometric maps rendered with cutaway (crates/render/tests/walls.rs)
"""

from __future__ import annotations

import copy
import json
import random
import shutil
import sys
from pathlib import Path

from pixelforge import iso, render, tiles
from pixelforge.model import Layer, Sprite

ROOT = Path(__file__).resolve().parents[1]
ART = ROOT / "tests" / "fixtures" / "art"
OUT = ROOT / "tests" / "golden_walls"
DIGITS = "0123456789abcdefghijklmnopqrstuvwxyz"


def enc(cel) -> list[str]:
    return ["".join(DIGITS[v] for v in row) for row in cel]


def bx(b: iso.Box) -> list[int]:
    return [b.x, b.y, b.a, b.b, b.h]


def iso_cases(rng: random.Random) -> dict:
    out: dict = {}
    # floor_box / wall_box / diamond_mask / quadrant_of / grid_uv over several tile shapes
    shapes = [(64, 32, 96), (64, 32, 32), (32, 16, 48), (32, 16, 16), (16, 8, 24), (48, 24, 60), (66, 34, 80)]
    out["shapes"] = []
    for fw, fh, th in shapes:
        case = {"fw": fw, "fh": fh, "th": th, "floor_box": bx(iso.floor_box(fw, fh, th, 3, 5)),
                "wall_box": {s: bx(iso.wall_box(s, fw, fh, th, 20, 3, 7, 2)) for s in ("west", "north")},
                "diamond": sorted(iso.diamond_mask(fw, fh, th)),
                "quadrants": "".join("0123"[["TL", "TR", "BL", "BR"].index(iso.quadrant_of(x, y, fw, fh, th))]
                                     for y in range(th) for x in range(fw)),
                "uv": [[x, y, *iso.grid_uv(x, y, fw, fh, th)] for x, y in
                       [(rng.randrange(-4, fw + 4), rng.randrange(-4, th + 4)) for _ in range(40)]]}
        out["shapes"].append(case)
    # raster on random iso-ish polygons (2:1 and vertical edges) and arbitrary ones
    out["raster"] = []
    for _ in range(40):
        b = iso.Box(rng.randrange(-5, 30), rng.randrange(-5, 30), rng.randrange(0, 9), rng.randrange(0, 9), rng.randrange(0, 15))
        for face, poly in b.faces().items():
            out["raster"].append({"poly": [list(p) for p in poly], "pixels": [list(p) for p in iso.raster(poly)]})
    for _ in range(20):
        poly = [(rng.randrange(-3, 20), rng.randrange(-3, 20)) for _ in range(rng.randrange(3, 7))]
        out["raster"].append({"poly": [list(p) for p in poly], "pixels": [list(p) for p in iso.raster(poly)]})
    # patterns: quarter steps (hit the exact edges), random floats, negatives
    out["pattern"] = []
    for kind in ("brick", "planks", "panels", "tiles", "stone"):
        for scale in (1, 2, 3):
            pts = [(s / 4, v / 4) for s in range(-40, 120, 7) for v in range(-40, 120, 9)]
            pts += [(rng.uniform(-30, 60), rng.uniform(-30, 60)) for _ in range(150)]
            out["pattern"].append({"kind": kind, "scale": scale,
                                   "samples": [[s, v, iso.pattern(kind, s, v, scale)] for s, v in pts]})
    # face_coords
    out["face_coords"] = []
    for _ in range(30):
        b = iso.Box(rng.randrange(0, 40), rng.randrange(0, 40), rng.randrange(1, 9), rng.randrange(1, 9), rng.randrange(0, 20))
        for face in ("top", "left", "right"):
            pts = [(rng.randrange(-5, 60), rng.randrange(-5, 60)) for _ in range(8)]
            out["face_coords"].append({"box": bx(b), "face": face,
                                       "samples": [[x, y, *iso.face_coords(b, face, x, y)] for x, y in pts]})
    # paint_boxes into blank cels
    out["paint"] = []
    W = H = 56
    patterns = ["brick", "planks", "panels", "tiles", "stone"]
    for n in range(90):
        boxes = [iso.Box(rng.randrange(8, 48), rng.randrange(10, 50), rng.randrange(0, 9), rng.randrange(0, 9),
                         rng.randrange(0, 24)) for _ in range(rng.randrange(1, 4))]
        colors = {"top": 2, "left": 3, "right": 4} if n % 3 else {"top": 5}
        if n % 7 == 1:
            colors = {"top": 6, "right": 7}
        textures = {}
        for face in ("top", "left", "right"):
            if rng.random() < 0.5:
                textures[face] = {"pattern": rng.choice(patterns), "line": 8 + rng.randrange(3),
                                  "accent": rng.choice([None, 11, 12])}
        outline = rng.choice([None, 1])
        highlight = rng.choice([None, 9])
        scale = rng.choice([1, 1, 2])
        tex_box = rng.choice([None, iso.Box(rng.randrange(8, 48), rng.randrange(10, 50), rng.randrange(1, 9),
                                            rng.randrange(1, 9), rng.randrange(0, 24))])
        context = [(rng.randrange(0, len(boxes) + 2),
                    iso.Box(rng.randrange(8, 48), rng.randrange(10, 50), rng.randrange(0, 9), rng.randrange(0, 9),
                            rng.randrange(0, 24))) for _ in range(rng.choice([0, 0, 1, 2]))]
        soft = rng.random() < 0.5
        cel = [[0] * W for _ in range(H)]
        count = iso.paint_boxes(cel, boxes, colors, outline, highlight, textures or None, scale, tex_box, context, soft)
        out["paint"].append({"w": W, "h": H, "boxes": [bx(b) for b in boxes], "colors": colors, "outline": outline,
                             "highlight": highlight, "textures": textures, "scale": scale,
                             "tex_box": bx(tex_box) if tex_box else None,
                             "context": [[p, bx(b)] for p, b in context], "soft_base": soft,
                             "count": count, "cel": enc(cel)})
    # paint_box: boxes hanging off the canvas edges
    for b in [iso.Box(-4, 2, 6, 6, 10), iso.Box(50, 40, 8, 3, 30), iso.Box(20, -3, 5, 5, 0)]:
        cel = [[0] * W for _ in range(H)]
        tex = {"left": {"pattern": "brick", "line": 8, "accent": 9}}
        count = iso.paint_box(cel, b, {"top": 2, "left": 3, "right": 4}, 1, 9, tex, 1)
        out["paint"].append({"w": W, "h": H, "boxes": [bx(b)], "colors": {"top": 2, "left": 3, "right": 4},
                             "outline": 1, "highlight": 9, "textures": tex, "scale": 1, "tex_box": None,
                             "context": [], "soft_base": False, "count": count, "cel": enc(cel)})
    # wall_segments
    out["segments"] = []
    for _ in range(40):
        side = rng.choice(["west", "north"])
        wall = iso.wall_box(side, 64, 32, 96, rng.randrange(10, 70), rng.randrange(1, 5), rng.randrange(0, 64), 0)
        ops = []
        for _ in range(rng.randrange(0, 3)):
            o = {"start": rng.randrange(-1, 16), "width": rng.randrange(1, 8), "height": rng.randrange(1, 50)}
            if rng.random() < 0.5:
                o["sill"] = rng.randrange(0, 30)
            ops.append(o)
        try:
            res = [bx(b) for b in iso.wall_segments(wall, side, ops)]
        except ValueError:
            res = None
        out["segments"].append({"wall": bx(wall), "side": side, "openings": ops, "result": res})
    # stairs and ladders
    out["stairs"] = []
    for fw in (64, 32, 48, 40):
        f = iso.floor_box(fw, fw // 2, fw * 3 // 2, 10, 20)
        for d in iso.CLIMB_DIRS:
            for steps in (1, 3, 4, 5, 7):
                z0, sh = rng.randrange(0, 10), rng.randrange(1, 8)
                out["stairs"].append({"floor": bx(f), "dir": d, "z0": z0, "steps": steps, "step_h": sh,
                                      "result": [bx(b) for b in iso.stair_boxes(f, d, z0, steps, sh)]})
    out["ladders"] = []
    for fw in (64, 32, 48):
        f = iso.floor_box(fw, fw // 2, fw * 3 // 2, 4, 8)
        for side in ("north", "west"):
            for height, gap, every in ((60, 1, 8), (33, 2, 5), (10, 0, 8), (64, 3, 3)):
                out["ladders"].append({"floor": bx(f), "side": side, "height": height, "gap": gap, "every": every,
                                       "result": [bx(b) for b in iso.ladder_boxes(f, side, height, gap, every)]})
    # line
    out["lines"] = []
    for d in ("dr", "dl", "ur", "ul", "up", "down"):
        for _ in range(4):
            cel = [[0] * 24 for _ in range(20)]
            x, y, n = rng.randrange(-3, 26), rng.randrange(-3, 22), rng.randrange(-1, 14)
            count = iso.line(cel, x, y, n, d, 5)
            out["lines"].append({"x": x, "y": y, "length": n, "dir": d, "count": count, "cel": enc(cel)})
    return out


def iso_tileset(base: Sprite, tw: int, th: int, fw: int, fh: int, cols: int, rows: int, layers: int = 1,
                frames: int = 1) -> Sprite:
    """A blank iso tileset with iso_base's palette; extra layers/frames get a marker pixel per tile."""
    s = Sprite.new("synthetic", cols * tw, rows * th, list(base.palette))
    s.tile_size = [tw, th]
    s.iso_floor = [fw, fh]
    for _ in range(layers - 1):
        s.layers.append(Layer("extra"))
        s.cels.append([s.blank()])
    for _ in range(frames - 1):
        s.durations.append(100)
        for layer in s.cels:
            layer.append(s.blank())
    for li, layer in enumerate(s.cels):
        for f, cel in enumerate(layer):
            for i in range(cols * rows):
                ox, oy = (i % cols) * tw, (i // cols) * th
                cel[oy + 1][ox + 1 + li + f] = 3 + li + f
    return s


def textures_for(s: Sprite, spec: dict | None) -> dict | None:
    if not spec:
        return None
    return {face: {"pattern": t["pattern"], "line": t["line"], "accent": t.get("accent")} for face, t in spec.items()}


def wallset_cases() -> list[dict]:
    base = Sprite.load(ART / "iso_base.json")
    cases = []

    def run(label: str, s: Sprite, fixture: str | None, name: str, style: dict, colors: dict, outline, highlight,
            textures) -> None:
        before = s.to_dict()
        tiles.generate_wall_set(s, name, copy.deepcopy(style), colors, outline, highlight, textures)
        expected = s.to_dict()
        # Cels are stored as the rows that differ from the input, to keep the file small.
        expected["cels"] = [{"height": len(rows), "changed": {str(y): r for y, r in enumerate(rows)
                                                               if y >= len(old) or old[y] != r}}
                            for rows, old in zip(expected["cels"], before["cels"])]
        cases.append({"label": label, "fixture": fixture, "input": None if fixture else before, "name": name,
                      "style": style, "colors": colors, "outline": outline, "highlight": highlight,
                      "textures": textures, "expected": expected})

    # Restyle the fixture's existing brick set in place (same style the fixture stores).
    st = copy.deepcopy(base.wall_sets[0].style)
    style = {k: st[k] for k in ("height", "thickness", "texture_scale", "door", "window", "slab")}
    brick_tex = {"left": {"pattern": "brick", "line": 7, "accent": 5}, "right": {"pattern": "brick", "line": 7, "accent": 4}}
    run("iso_base brick restyle", Sprite.load(ART / "iso_base.json"), "iso_base", "brick", style,
        {"top": 2, "left": 3, "right": 4}, 1, 6, brick_tex)
    # New sets on smaller synthetic tilesets, many styles.
    variants = [
        ("planks, no outline", (32, 48, 32, 16, 8, 1), {"height": 32, "thickness": 2, "texture_scale": 1,
          "door": {"start": 2, "width": 4, "height": 23}, "window": {"start": 3, "width": 3, "height": 10, "sill": 12}},
         {"top": 5, "left": 6, "right": 7}, None, None,
         {"left": {"pattern": "planks", "line": 1, "accent": None}, "right": {"pattern": "planks", "line": 1, "accent": 2}}),
        ("panels scale 2, highlight", (32, 48, 32, 16, 8, 2), {"height": 32, "thickness": 3, "texture_scale": 2,
          "door": {"start": 2, "width": 4, "height": 23}, "window": {"start": 2, "width": 4, "height": 10, "sill": 12},
          "low": 8, "slab": 3},
         {"top": 8, "left": 9, "right": 10}, 1, 11,
         {"top": {"pattern": "tiles", "line": 1, "accent": None}, "left": {"pattern": "panels", "line": 1, "accent": 12},
          "right": {"pattern": "panels", "line": 2, "accent": 12}}),
        ("stone, flat top only colors", (32, 48, 32, 16, 8, 1), {"height": 30, "thickness": 4, "texture_scale": 1,
          "door": {"start": 1, "width": 5, "height": 22}, "window": {"start": 3, "width": 2, "height": 9, "sill": 11}},
         {"top": 3, "left": 3, "right": 3}, 1, None,
         {"left": {"pattern": "stone", "line": 1, "accent": None}, "right": {"pattern": "stone", "line": 2, "accent": None}}),
        ("untextured, no openings", (32, 48, 32, 16, 8, 1), {"height": 32, "thickness": 1, "texture_scale": 1,
          "door": {"start": 2, "width": 4, "height": 20}},
         {"top": 4, "left": 5, "right": 6}, 1, 2, None),
        ("tall walls spill upward", (32, 40, 32, 16, 8, 1), {"height": 34, "thickness": 2, "texture_scale": 1,
          "door": {"start": 2, "width": 4, "height": 20}, "window": {"start": 3, "width": 3, "height": 8, "sill": 10}},
         {"top": 4, "left": 5, "right": 6}, 1, 2,
         {"left": {"pattern": "brick", "line": 7, "accent": 8}}),
        ("multi layer + frame", (32, 48, 32, 16, 8, 1), {"height": 32, "thickness": 3, "texture_scale": 1,
          "door": {"start": 2, "width": 4, "height": 23}, "window": {"start": 2, "width": 4, "height": 9, "sill": 12}},
         {"top": 2, "left": 3, "right": 4}, 1, 6, brick_tex),
    ]
    for label, (tw, th, fw, fh, cols, rows), style, colors, outline, highlight, tex in variants:
        multi = "multi" in label
        s = iso_tileset(base, tw, th, fw, fh, cols, rows, 2 if multi else 1, 2 if multi else 1)
        run(label, s, None, "walls", style, colors, outline, highlight, tex)
    # A set that lacks the newer variants gets them appended, existing tiles redrawn in place.
    s = iso_tileset(base, 32, 48, 32, 16, 8, 1)
    style = {"height": 32, "thickness": 2, "texture_scale": 1, "door": {"start": 2, "width": 4, "height": 23},
             "window": {"start": 3, "width": 3, "height": 10, "sill": 12}}
    tiles.generate_wall_set(s, "old", copy.deepcopy(style), {"top": 5, "left": 6, "right": 7}, 1, None, None)
    ws = s.wall_sets[0]
    for k in [k for k in ws.tiles if k.split(":")[1:2] in (["low"], ["lowdoor"]) or k.startswith("slab") or k == "post_low"]:
        del ws.tiles[k]
    run("old set gains new variants", s, None, "old", style, {"top": 8, "left": 9, "right": 10}, 1, 2, None)
    # A second set appended after an existing one.
    s = iso_tileset(base, 32, 48, 32, 16, 8, 1)
    tiles.generate_wall_set(s, "first", copy.deepcopy(style), {"top": 5, "left": 6, "right": 7}, None, None, None)
    run("second set after another", s, None, "plank", {"height": 32, "thickness": 2, "texture_scale": 1,
        "door": {"start": 3, "width": 4, "height": 25}, "window": {"start": 4, "width": 3, "height": 10, "sill": 10}},
        {"top": 9, "left": 10, "right": 11}, 1, None,
        {"left": {"pattern": "planks", "line": 1, "accent": 12}, "right": {"pattern": "planks", "line": 1, "accent": None}})
    return cases


def map_dict(m: tiles.Tilemap) -> dict:
    return m.to_dict()


def level_cells(layers) -> list[dict]:
    return [{"name": l.name, "cells": [c for row in l.cells for c in row]} for l in layers]


def synthetic_maps(ts: Sprite, rng: random.Random) -> list[tiles.Tilemap]:
    ws = ts.wall_sets[0]
    maps = []

    def blank(name: str, cols: int, rows: int, layers=("floor", "west_wall", "north_wall", "object")) -> tiles.Tilemap:
        m = tiles.Tilemap.new(name, ts.name, cols, rows, "isometric")
        m.layers = [tiles.MapLayer(n, [[-1] * cols for _ in range(rows)]) for n in layers]
        return m

    def room(m, layers, x0, y0, x1, y1, door=None, window=None):
        by = {l.name: l for l in layers}
        for y in range(y0, y1):
            by["west_wall"].cells[y][x0] = ws.tiles["west:straight:0"]
            if x1 < m.cols:
                by["west_wall"].cells[y][x1] = ws.tiles["west:straight:0"]
        for x in range(x0, x1):
            by["north_wall"].cells[y0][x] = ws.tiles["north:straight:0"]
            if y1 < m.rows:
                by["north_wall"].cells[y1][x] = ws.tiles["north:straight:0"]
        if door:
            l, x, y = door
            by[l].cells[y][x] = ws.tiles[f"{l.split('_')[0]}:door:0"]
        if window:
            l, x, y = window
            by[l].cells[y][x] = ws.tiles[f"{l.split('_')[0]}:window:0"]

    m = blank("rooms", 10, 9)
    for l in m.layers[:1]:
        l.cells = [[0] * 10 for _ in range(9)]
    room(m, m.layers, 1, 1, 4, 4, door=("north_wall", 2, 4), window=("west_wall", 4, 2))
    room(m, m.layers, 5, 2, 9, 7, door=("west_wall", 5, 5))
    m.layers[1].cells[8][2] = ws.tiles["west:low:0"]
    m.layers[2].cells[8][3] = ws.tiles["north:lowdoor:2"]
    maps.append(m)
    # Room against the map's top-left edges, nested room, stray posts and a low run.
    m = blank("edges", 8, 8)
    room(m, m.layers, 0, 0, 3, 3)
    room(m, m.layers, 4, 4, 7, 7, door=("north_wall", 5, 4))
    m.layers[1].cells[6][0] = ws.tiles["post"]
    m.layers[1].cells[7][7] = ws.tiles["post_low"]
    for x in range(3, 7):
        m.layers[2].cells[1][x] = ws.tiles["north:low:0"]
    m.layers[1].cells[1][3] = ws.tiles["west:low:3"]
    maps.append(m)
    # No west_wall layer at all; duplicate layer names.
    m = blank("north only", 6, 5, ("floor", "north_wall", "object"))
    for x in range(1, 5):
        m.layers[1].cells[2][x] = ws.tiles["north:door:3" if x == 2 else "north:straight:1"]
    maps.append(m)
    m = blank("duplicate layers", 6, 6, ("floor", "west_wall", "north_wall", "west_wall"))
    room(m, m.layers, 1, 1, 4, 4)
    room(m, [m.layers[0], m.layers[3], m.layers[2]], 2, 2, 5, 5)
    maps.append(m)
    # Random walls.
    keys = [k for k in ws.tiles if k.split(":")[0] in ("west", "north")]
    for n in range(12):
        cols, rows = rng.randrange(3, 11), rng.randrange(3, 11)
        m = blank(f"random{n}", cols, rows)
        for y in range(rows):
            for x in range(cols):
                for li, side in ((1, "west"), (2, "north")):
                    r = rng.random()
                    if r < 0.35:
                        k = rng.choice([k for k in keys if k.startswith(side)] if rng.random() < 0.9 else keys)
                        m.layers[li].cells[y][x] = ws.tiles[k]
                    elif r < 0.4 and li == 1:
                        m.layers[li].cells[y][x] = ws.tiles[rng.choice(["post", "post_low"])]
                    elif r < 0.42:
                        m.layers[li].cells[y][x] = rng.randrange(0, 24)
        maps.append(m)
    # Two-level maps for slabs.
    for n, (cols, rows) in enumerate([(6, 5), (7, 7), (5, 8)]):
        m = blank(f"levels{n}", cols, rows, ("floor", "west_wall", "north_wall") if n != 1 else ("floor", "object", "ceiling"))
        m.levels = [[tiles.MapLayer(name, [[-1] * cols for _ in range(rows)]) for name in ("floor", "west_wall")]]
        for y in range(rows):
            for x in range(cols):
                if rng.random() < 0.55:
                    m.levels[0][0].cells[y][x] = rng.randrange(0, 24)
        if n == 1:
            m.layers[2].cells[0][0] = ws.tiles["slab:e"]
            m.layers[2].cells[3][3] = ws.tiles["slab:es"]
        if n == 2:
            m.levels.append([tiles.MapLayer("floor", [[1] * cols for _ in range(rows)])])
        maps.append(m)
    return maps


def map_cases(rng: random.Random) -> list[dict]:
    ts = Sprite.load(ART / "iso_base.json")
    base = tiles.Tilemap.load(ART / "maps" / "base.json")
    ws = ts.wall_sets[0]
    cases = []
    for m in [base, *synthetic_maps(ts, rng)]:
        case = {"map": map_dict(m), "levels": []}
        for level in range(m.level_count):
            lc = {"level": level, "interior": sorted(list(c) for c in tiles.interior_cells(m, ts, level)),
                  "cutaway": level_cells(tiles.cutaway_layers(m, ts, level))}
            r = copy.deepcopy(m)
            lc["retile_count"] = tiles.retile_walls(r, level, ts, ws)
            lc["retile"] = level_cells(r.level_layers(level))
            r = copy.deepcopy(m)
            lc["slab_count"] = tiles.retile_slabs(r, ts, level)
            lc["slabs"] = map_dict(r)
            case["levels"].append(lc)
        cases.append(case)
    return cases


def render_cases(rng: random.Random) -> list[dict]:
    ts = Sprite.load(ART / "iso_base.json")
    base = tiles.Tilemap.load(ART / "maps" / "base.json")
    synth = synthetic_maps(ts, random.Random(7))
    out = []
    for m in [base, synth[0], synth[1]]:
        for top in range(m.level_count):
            for cut, lit in ((True, False), (False, False), (True, True)):
                f = f"render_{m.name.replace(' ', '_')}_top{top}{'_cut' if cut else ''}{'_lit' if lit else ''}.png"
                # lit: shadows and lighting together with cutaway (ported separately, so checked together)
                tiles.render_map(m, ts, render.composite, top_level=top, cutaway=cut, shadows=lit, lighting=lit).save(OUT / f)
                out.append({"file": f, "map": None if m is base else map_dict(m), "top_level": top, "cutaway": cut,
                            "shadows": lit, "lighting": lit})
    return out


def main() -> int:
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir(parents=True)
    rng = random.Random(20261209)
    dump = lambda name, v: (OUT / name).write_text(json.dumps(v, separators=(",", ":")))  # noqa: E731
    dump("iso.json", iso_cases(rng))
    dump("wallsets.json", wallset_cases())
    dump("maps.json", map_cases(rng))
    dump("render.json", render_cases(rng))
    print("wrote", ", ".join(f"{p.name} ({p.stat().st_size // 1024} KB)" for p in sorted(OUT.iterdir())))
    return 0


if __name__ == "__main__":
    sys.exit(main())
