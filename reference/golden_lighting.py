"""Golden data for markers, units, shadows and lighting (tiles.py).

Run from the worktree root:
    uv run --project ../pixel_art_generator python reference/golden_lighting.py
Writes tests/golden_lighting/ (JSON inputs + expected JSON / PNG outputs).
"""

from __future__ import annotations

import copy
import json
import math
import random
import shutil
from pathlib import Path

from PIL import Image, ImageDraw

from pixelforge import render, tiles
from pixelforge.model import Sprite

ROOT = Path(__file__).resolve().parents[1]
ART = ROOT / "tests" / "fixtures" / "art"
OUT = ROOT / "tests" / "golden_lighting"


def dump(name: str, obj) -> None:
    (OUT / name).write_text(json.dumps(obj, separators=(",", ":")))


def convex(pts) -> bool:
    cross = [(b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0])
             for a, b, c in zip(pts, pts[1:] + pts[:1], pts[2:] + pts[:2])]
    return all(c >= 0 for c in cross) or all(c <= 0 for c in cross)


def area(pts) -> float:
    return abs(sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(pts, pts[1:] + pts[:1]))) / 2


def primitives() -> None:
    """Random polygons and lines drawn with PIL, as lists of lit pixels, to pin the draw.rs port."""
    rng = random.Random(7)
    cases = []
    W = H = 32
    for i in range(400):
        kind = rng.choice(["fill", "outline", "line", "line", "both"])
        n = 4 if kind != "line" else rng.randint(2, 4)
        if i % 4 == 0 and kind in ("fill", "outline", "both"):
            n = 3
        pts = [(rng.uniform(-4, W + 4), rng.uniform(-4, H + 4)) for _ in range(n)]
        if rng.random() < .5:  # grid-aligned, like cell corners
            pts = [(float(round(x)), float(round(y))) for x, y in pts]
        # Markers only draw convex, fat polygons; Pillow's corner joining for needle-thin ones isn't ported.
        if kind in ("fill", "both") and (not convex(pts) or area(pts) < 150):
            continue
        width = rng.choice([2, 2, 3, 4])
        im = Image.new("RGBA", (W, H), (0, 0, 0, 0))
        d = ImageDraw.Draw(im)
        if kind == "fill":
            d.polygon(pts, fill=(255, 0, 0, 255))
        elif kind == "outline":
            d.polygon(pts, fill=None, outline=(255, 0, 0, 255))
        elif kind == "both":
            d.polygon(pts, fill=(255, 0, 0, 90), outline=(0, 0, 0, 255))
        else:
            d.line(pts, fill=(255, 0, 0, 255), width=width, joint="curve")
        code = {(255, 0, 0, 255): 0, (255, 0, 0, 90): 1, (0, 0, 0, 255): 2}
        lit = [[x, y, code[im.getpixel((x, y))]] for y in range(H) for x in range(W) if im.getpixel((x, y))[3]]
        cases.append({"kind": kind, "pts": pts, "width": width, "w": W, "h": H, "lit": lit})
    for i in range(300):  # marker-style arrowheads and diamonds
        r = rng.choice([4, 6, 9, 12])
        if i % 3 == 0:
            cx, cy = rng.uniform(4, 28), rng.uniform(4, 28)
            if rng.random() < .5:
                cx, cy = float(round(cx)), float(round(cy))
            pts = [(cx, cy - r), (cx + r, cy), (cx, cy + r), (cx - r, cy)]
        else:
            x0, y0, x1, y1 = (rng.uniform(0, W) for _ in range(4))
            if rng.random() < .5:
                x0, y0, x1, y1 = (float(round(v)) for v in (x0, y0, x1, y1))
            ang, n = math.atan2(y1 - y0, x1 - x0), r * 1.5
            pts = [(x1, y1), (x1 - n * math.cos(ang - .45), y1 - n * math.sin(ang - .45)),
                   (x1 - n * math.cos(ang + .45), y1 - n * math.sin(ang + .45))]
        im = Image.new("RGBA", (W, H), (0, 0, 0, 0))
        arrow = i % 3 != 0
        ImageDraw.Draw(im).polygon(pts, fill=(255, 0, 0, 255 if arrow else 90), outline=None if arrow else (0, 0, 0, 255))
        code = {(255, 0, 0, 255): 0, (255, 0, 0, 90): 1, (0, 0, 0, 255): 2}
        lit = [[x, y, code[im.getpixel((x, y))]] for y in range(H) for x in range(W) if im.getpixel((x, y))[3]]
        cases.append({"kind": "fill" if arrow else "both", "pts": pts, "width": 1, "w": W, "h": H, "lit": lit})
    dump("primitives.json", cases)


def load_ts(name: str) -> Sprite:
    return Sprite.load(ART / f"{name}.json")


def load_map(name: str) -> tiles.Tilemap:
    return tiles.Tilemap.load(ART / "maps" / f"{name}.json")


def marker_helpers() -> None:
    """make_marker, marker_color, cell_px, parse_color, shadow_offsets."""
    iso, ts = load_map("base"), load_ts("iso_base")
    flat, fts = load_map("Meadow"), load_ts("grass_tiles")
    cases = []
    good = [
        dict(id=1, name="start", type="spawn", shape="point", level=0, x=3.5, y=4.5, props={"team": "red", "hp": 3, "ok": True}),
        dict(id=2, name="zone", type="trigger", shape="rect", level=1, x=1.0, y=1.0, w=2.0, h=1.5),
        dict(id=3, name="guard", type="patrol", shape="path", level=0, x=9, y=9, points=[[0, 0], [5, 0], [5, 4.5]]),
        dict(id=4, name="edge", type="spawn", shape="point", level=0, x=12.0, y=10.0),
        dict(id=5, name="lamp", type="light", shape="point", level=1, x=2.5, y=2.5, props={"radius": 3.5, "color": "#80c0ff"}),
    ]
    bad = [
        dict(id=1, name="a", type="t", shape="blob", level=0, x=1, y=1),
        dict(id=1, name="a", type="t", shape="point", level=2 + 1, x=1, y=1),
        dict(id=1, name="a", type="t", shape="point", level=0, x=13, y=1),
        dict(id=1, name="a", type="t", shape="rect", level=0, x=1, y=1, w=0, h=1),
        dict(id=1, name="a", type="t", shape="rect", level=0, x=11, y=1, w=2, h=1),
        dict(id=1, name="a", type="t", shape="path", level=0, x=0, y=0, points=[[0, 0]]),
        dict(id=1, name="a", type="t", shape="point", level=0, x=1, y=1, props={"k": [1]}),
        dict(id=1, name="a", type="t", shape="point", level=0, x=1, y=1, props={"k": None}),
    ]
    for kw in good:
        cases.append({"args": kw, "marker": tiles.make_marker(iso, **kw)})
    for kw in bad:
        try:
            tiles.make_marker(iso, **kw)
            raise AssertionError("expected failure")
        except ValueError:
            cases.append({"args": kw, "marker": None})
    types = ["spawn", "light", "trigger", "patrol", "exit", "npc", "x", "", "Spawn", "door", "chest", "enemy", "loot"]
    colors = {t: list(tiles.marker_color(t)) for t in types}
    pts = []
    for m, t, tag in ((iso, ts, "iso"), (flat, fts, "ortho")):
        for level in range(m.level_count):
            for gx, gy in ((0, 0), (3.5, 4.5), (6, 2.25), (12, 10), (0.3, 7.7)):
                pts.append({"map": tag, "level": level, "gx": gx, "gy": gy, "px": list(tiles.cell_px(m, t, gx, gy, level))})
    pc = [None, "", "#ffd890", "80c0ff", "#80c0f", "#xyz", "#12", 0, "#ABCDEF", "#fff", "zzzzzz1", "#00ff00ff"]
    parse = [{"in": v, "out": list(tiles.parse_color(v))} for v in pc]
    sh = {}
    sheet = render.composite(ts, 0)
    tw, th, tcols, _ = ts.tile_grid()
    for t in range(0, ts.tile_count, 3):
        ox, oy = ts.tile_origin(t)
        sh[str(t)] = [list(p) for p in tiles.shadow_offsets(sheet.crop((ox, oy, ox + tw, oy + th)))]
    dump("helpers.json", {"markers": cases, "colors": colors, "cell_px": pts, "parse_color": parse, "shadow_offsets": sh})


def with_markers(m: tiles.Tilemap, markers: list[dict]) -> tiles.Tilemap:
    m = tiles.Tilemap.from_dict(copy.deepcopy(m.to_dict()))
    m.markers = [tiles.make_marker(m, **kw) for kw in markers]
    return m


MARKERS_ISO = [
    dict(id=1, name="", type="spawn", shape="point", level=0, x=3.5, y=4.5),
    dict(id=2, name="", type="trigger", shape="rect", level=0, x=2.0, y=3.0, w=3.0, h=2.0),
    dict(id=3, name="", type="patrol", shape="path", level=0, x=1.0, y=1.0, points=[[1, 1], [8, 2], [9, 8], [3, 7]]),
    dict(id=4, name="", type="exit", shape="point", level=1, x=6.5, y=5.5),
    dict(id=5, name="", type="zone", shape="rect", level=1, x=0.0, y=0.0, w=1.5, h=2.5),
    dict(id=6, name="", type="patrol", shape="path", level=1, x=2.0, y=2.0, points=[[2, 2], [4, 3]]),
]
MARKERS_FLAT = [
    dict(id=1, name="", type="spawn", shape="point", level=0, x=3.5, y=4.5),
    dict(id=2, name="", type="trigger", shape="rect", level=0, x=10.0, y=3.0, w=5.0, h=4.0),
    dict(id=3, name="", type="patrol", shape="path", level=0, x=1.0, y=1.0, points=[[1, 1], [20, 3], [25, 15], [4, 18]]),
]


def marker_draw() -> None:
    cases = []
    setups = [("base", "iso_base", MARKERS_ISO), ("Meadow", "grass_tiles", MARKERS_FLAT)]
    for mname, tsname, marks in setups:
        m = with_markers(load_map(mname), marks)
        ts = load_ts(tsname)
        dump(f"markers_map_{mname}.json", m.to_dict())
        for scale in (1, 2, 3, 4):
            for top in (None, 0):
                if top is not None and m.level_count == 1:
                    continue
                img = Image.new("RGBA", (_map_w(m, ts) * scale, _map_h(m, ts) * scale), (0, 0, 0, 0))
                tiles.draw_markers(img, m, ts, scale, top)
                f = f"markers_{mname}_s{scale}_{'all' if top is None else top}.png"
                img.save(OUT / f)
                cases.append({"file": f, "map": f"markers_map_{mname}.json", "tileset": tsname, "scale": scale, "top_level": top})
    dump("markers_manifest.json", cases)


def _map_w(m, ts):
    if m.orientation == "isometric":
        fw, _ = ts.iso_floor
        return (m.cols + m.rows) * fw // 2
    return m.cols * ts.tile_grid()[0]


def _map_h(m, ts):
    if m.orientation == "isometric":
        fw, fh = ts.iso_floor
        th = ts.tile_grid()[1]
        return (m.cols + m.rows) * fh // 2 + th - fh + (m.level_count - 1) * tiles.level_height(m, ts)
    return m.rows * ts.tile_grid()[1]


LIGHTS = [
    dict(id=1, name="", type="light", shape="point", level=0, x=3.5, y=4.5, props={"radius": 4, "color": "#ffd890", "intensity": 1}),
    dict(id=2, name="", type="light", shape="rect", level=0, x=7.0, y=2.0, w=2.0, h=2.0, props={"radius": 2.5, "color": "#60a0ff", "intensity": 0.6}),
    dict(id=3, name="", type="light", shape="point", level=0, x=9.0, y=7.0, props={"radius": 5.5, "color": "bad", "intensity": 2.0}),
    dict(id=4, name="", type="light", shape="point", level=1, x=2.5, y=2.5, props={"radius": 3}),
    dict(id=5, name="", type="light", shape="point", level=0, x=0.0, y=0.0, props={"radius": 3, "color": "#ff4020", "intensity": 1.5}),
]


def hero_unit(x, y, level, pivot=(8, 15)) -> tiles.PlacedUnit:
    return tiles.PlacedUnit(render.composite(load_ts("hero"), 0), pivot, x, y, level)


def render_cases() -> None:
    """render_map with shadows / lighting / indoor / units."""
    base = load_map("base")
    ts = load_ts("iso_base")
    lit = with_markers(base, LIGHTS)
    dump("map_base_lights.json", lit.to_dict())
    hero = render.composite(load_ts("hero"), 0)
    hero.save(OUT / "unit_hero.png")
    unit_specs = [dict(x=3, y=3, level=0, pivot=[8, 15]), dict(x=2, y=2, level=0, pivot=[8, 15]), dict(x=0, y=0, level=0, pivot=[8, 15]),
                  dict(x=5, y=2, level=1, pivot=[8, 15]), dict(x=11, y=9, level=0, pivot=[0, 0]), dict(x=6, y=4, level=0, pivot=[-5, 40])]
    combos = [
        ("base", dict(shadows=True)),
        ("base", dict(shadows=True, top_level=0)),
        ("base", dict(lighting=True)),
        ("base", dict(lighting=True, indoor=0.0)),
        ("base", dict(lighting=True, indoor=0.6)),
        ("base", dict(shadows=True, lighting=True, indoor=0.4)),
        ("base", dict(units=True)),
        ("base", dict(units=True, shadows=True, lighting=True)),
        ("lights", dict(lighting=True)),
        ("lights", dict(lighting=True, indoor=0.0)),
        ("lights", dict(lighting=True, top_level=0, indoor=0.8)),
        ("lights", dict(shadows=True, lighting=True, units=True)),
        ("lights", dict(shadows=True, lighting=True, units=True, indoor=1.0, top_level=0)),
        ("lights", dict(shadows=False, lighting=False)),
    ]
    manifest = []
    for i, (which, o) in enumerate(combos):
        m = lit if which == "lights" else base
        units = [tiles.PlacedUnit(hero, tuple(u["pivot"]), u["x"], u["y"], u["level"]) for u in unit_specs] if o.get("units") else None
        img = tiles.render_map(m, ts, render.composite, top_level=o.get("top_level"), units=units, shadows=o.get("shadows", False),
                               lighting=o.get("lighting", False), indoor=o.get("indoor", 0.25))
        f = f"render_{i:02d}.png"
        img.save(OUT / f)
        manifest.append({"file": f, "map": "map_base_lights.json" if which == "lights" else "base", "opts": o, "units": unit_specs if o.get("units") else []})
    dump("render_manifest.json", manifest)

    # apply_light straight on noise, fractional centers, odd parameters
    rng = random.Random(3)
    noise = Image.new("RGBA", (96, 64))
    noise.putdata([(rng.randrange(256), rng.randrange(256), rng.randrange(256), rng.choice([0, 255, 255, 128])) for _ in range(96 * 64)])
    noise.save(OUT / "noise.png")
    lights = []
    for cx, cy, fw, fh, radius, color, inten in [
        (48, 32, 16, 8, 4, (255, 216, 144), 1), (10.5, 5.25, 16, 8, 3.3, (96, 160, 255), 0.5), (90, 60, 32, 16, 2, (255, 64, 32), 2.5),
        (-5, 20, 16, 8, 6, (255, 255, 255), 1), (48, 32, 64, 32, 1, (10, 200, 10), 0.0), (47.5, 31.5, 8, 4, 8, (255, 216, 144), 1.2),
    ]:
        im = noise.copy()
        tiles.apply_light(im, cx, cy, fw, fh, radius, color, inten)
        f = f"light_{len(lights):02d}.png"
        im.save(OUT / f)
        lights.append({"file": f, "args": [cx, cy, fw, fh, radius, list(color), inten]})
    dump("light_manifest.json", lights)


def edit(m: tiles.Tilemap, ops: list[dict]) -> None:
    for o in ops:
        layer = next(l for l in m.level_layers(o["level"]) if l.name == o["layer"])
        layer.cells[o["y"]][o["x"]] = o["v"]


def ts_summary(ts: Sprite, before: Sprite) -> dict:
    tw, th, cols, _ = ts.tile_grid()
    pool = sorted(int(i) for i, p in ts.tile_props.items() if p.get("shadow"))
    cel = ts.cels[0][0]
    shadow = {}
    for t in pool:
        ox, oy = ts.tile_origin(t)
        shadow[str(t)] = [[x, y, cel[oy + y][ox + x]] for x in range(tw) for y in range(th) if cel[oy + y][ox + x]]
    return {"width": ts.width, "height": ts.height, "palette": list(ts.palette), "tile_props": copy.deepcopy(ts.tile_props),
            "tile_kinds": dict(ts.tile_kinds), "shadow_tiles": shadow, "tile_count": ts.tile_count}


def bake_cases() -> None:
    scenarios = {
        "all": [dict(level=None)],
        "level0": [dict(level=0)],
        "level1": [dict(level=1)],
        "rebake": [
            dict(level=None),
            dict(level=None, ops=[dict(level=0, layer="object", x=4, y=6, v=13), dict(level=0, layer="north_wall", x=8, y=4, v=47)]),
            dict(level=None, ops=[dict(level=0, layer="object", x=4, y=6, v=-1), dict(level=0, layer="object", x=2, y=8, v=15)]),
            dict(level=None, ops=[dict(level=0, layer="object", x=9, y=9, v=15)]),
        ],
        "keep": [
            dict(level=None),
            dict(level=None, keep=[120, 121], clear_shadow=True, ops=[dict(level=0, layer="object", x=3, y=3, v=13)]),
        ],
    }
    out = {}
    for name, steps in scenarios.items():
        m, ts = load_map("base"), load_ts("iso_base")
        before = load_ts("iso_base")
        res = []
        for st in steps:
            if st.get("clear_shadow"):
                for lv in range(m.level_count):
                    for l in m.level_layers(lv):
                        if l.name == "shadow":
                            l.cells = [[-1] * m.cols for _ in range(m.rows)]
            edit(m, st.get("ops", []))
            r = tiles.bake_shadows(m, ts, render.composite, st["level"], set(st.get("keep", [])))
            res.append({"step": st, "result": list(r), "map": copy.deepcopy(m.to_dict()), "ts": ts_summary(ts, before)})
        out[name] = res
    try:
        tiles.bake_shadows(load_map("Meadow"), load_ts("grass_tiles"), render.composite)
        raise AssertionError
    except ValueError:
        pass
    dump("bake.json", out)


def main() -> None:
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir(parents=True)
    primitives()
    marker_helpers()
    marker_draw()
    render_cases()
    bake_cases()


if __name__ == "__main__":
    main()
