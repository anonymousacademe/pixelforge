"""Golden data for the lint / palette / template / Tiled-export port.

Run from the repo root:
    uv run --project ../pixel_art_generator python reference/golden_lint_export.py

Reads tests/fixtures/art, builds synthetic inputs, runs the Python functions and writes
inputs + expected outputs into tests/golden_lint_export/ (manifest.json, inputs/, expected/).
"""

from __future__ import annotations

import copy
import json
import random
import shutil
import tempfile
from pathlib import Path

from pixelforge import lint, palette, tiles
from pixelforge.model import GRID_CHARS, Sprite

ROOT = Path(__file__).resolve().parents[1]
ART = ROOT / "tests" / "fixtures" / "art"
OUT = ROOT / "tests" / "golden_lint_export"


def sprite_dict(name, w, h, palette_, layers, tile_size=None, iso_floor=None, **extra):
    """layers: list of (name, visible, rows-of-grid-strings)."""
    d = {"name": name, "width": w, "height": h, "palette": palette_,
         "layers": [{"name": n, "visible": v} for n, v, _ in layers],
         "durations": [100], "cels": [rows for _, _, rows in layers],
         "tags": [], "format": "pixelforge/1"}
    if tile_size:
        d["tile_size"] = tile_size
    if iso_floor:
        d["iso_floor"] = iso_floor
    d.update(extra)
    return d


def main() -> int:
    shutil.rmtree(OUT, ignore_errors=True)
    (OUT / "inputs").mkdir(parents=True)
    (OUT / "expected").mkdir(parents=True)
    rng = random.Random(1234)
    manifest: dict = {"lint": [], "ramp": [], "nearest": [], "templates": [], "tiled": [], "project": None}

    def put(name: str, d: dict) -> str:
        (OUT / "inputs" / name).write_text(json.dumps(d, indent=1))
        return f"inputs/{name}"

    # ---- lint --------------------------------------------------------------------------
    sprite_refs: list[tuple[str, str, Sprite]] = []
    for p in sorted(ART.glob("*.json")):
        sprite_refs.append((f"fixture:{p.name}", p.stem, Sprite.load(p)))

    def synth(name: str, d: dict) -> None:
        ref = put(f"{name}.json", d)
        sprite_refs.append((ref, name, Sprite.from_dict(d)))

    pal16 = ["#000000", "#ffffff", "#ff0000", "#00ff00", "#0000ff", "#ffff00", "#ff00ff", "#00ffff"]
    for i in range(14):
        w, h = rng.choice([8, 12, 16, 24, 33]), rng.choice([8, 12, 16, 20])
        density = rng.choice([0.05, 0.15, 0.4, 0.8])
        ncol = rng.choice([2, 3, 5, 8])
        layers = []
        for li in range(rng.choice([1, 2])):
            rows = ["".join(GRID_CHARS[rng.randint(1, ncol)] if rng.random() < density else "." for _ in range(w)) for _ in range(h)]
            layers.append((f"L{li}", li == 0 or rng.random() < 0.7, rows))
        synth(f"rand{i}", sprite_dict(f"rand{i}", w, h, pal16, layers))
    # outlined blobs: jaggies on the outline, clumps, edge touches
    for i in range(6):
        w = h = 20
        rows = [["."] * w for _ in range(h)]
        for y in range(h):
            for x in range(w):
                if (x - 10) ** 2 + (y - 10) ** 2 <= rng.choice([25, 36, 64, 100, 121]) and rng.random() < 0.97:
                    rows[y][x] = "1"
                if rng.random() < 0.05:
                    rows[y][x] = "2"
        rows = ["".join(r) for r in rows]
        synth(f"blob{i}", sprite_dict(f"blob{i}", w, h, ["#101010", "#ff8800", "#00aa00"], [("a", True, rows)]))
    # more than 40 findings of one kind + more than 16 colors
    big = ["".join(GRID_CHARS[rng.randint(1, 20)] if (x + y) % 2 == 0 else "." for x in range(30)) for y in range(30)]
    synth("noisy", sprite_dict("noisy", 30, 30, [f"#{i * 12:02x}{255 - i * 9:02x}{i * 5:02x}" for i in range(1, 22)], [("a", True, big)]))
    synth("noisy_tileset", sprite_dict("noisy_tileset", 30, 30, [f"#{i * 12:02x}{255 - i * 9:02x}{i * 5:02x}" for i in range(1, 22)], [("a", True, big)], tile_size=[10, 10]))

    # iso tiles with wobbly 2:1 edges
    def diamond(tw, th, wobble):
        rows = []
        for y in range(th):
            half = 2 * (y + 1) if y < th // 2 else 2 * (th - y)
            l, r = tw // 2 - half, tw // 2 + half - 1
            if wobble and rng.random() < 0.35:
                l += rng.choice([-1, 1])
            if wobble and rng.random() < 0.35:
                r += rng.choice([-1, 1])
            l, r = max(0, l), min(tw - 1, r)
            rows.append("." * l + "1" * (r - l + 1) + "." * (tw - 1 - r))
        return rows

    for i in range(8):
        tw, th = 32, 16
        tiles_rows = [diamond(tw, th, wobble=(i % 4 != 0)) for _ in range(6)]  # 3x2 tiles
        rows = []
        for ty in range(2):
            for y in range(th):
                rows.append("".join(tiles_rows[ty * 3 + tx][y] for tx in range(3)))
        extra = {}
        if i % 2:
            extra["tile_props"] = {"1": {"climb": "stairs", "dir": "north"}, "2": {"climb": "ladder"}}
            extra["terrains"] = [{"name": "t", "source": [0, 3], "tiles": {"255": 4}, "kind": ""}]
            extra["wall_sets"] = [{"name": "w", "style": {}, "tiles": {"post": 5, "west:wall:0": 2, "west:wall:3": 1}}]
        iso = [32, 16] if i != 5 else None
        synth(f"iso{i}", sprite_dict(f"iso{i}", 96, 32, ["#222222"], [("a", True, rows)], tile_size=[tw, th] if i != 6 else None, iso_floor=iso, **extra))
        if i == 6:  # iso floor without tile size: whole sprite is one "tile"
            pass

    project_palettes = [None, [], ["#000000", "#FFFFFF"], ["#101010", "#ff8800", "#00aa00", "#ff0000"]]
    for ref, name, s in sprite_refs:
        for f in range(s.frame_count):
            for pi, pp in enumerate(project_palettes):
                if pi and rng.random() < 0.5 and not name.startswith("blob"):
                    continue
                manifest["lint"].append({"sprite": ref, "frame": f, "project_palette": pp, "expected": lint.lint_frame(s, f, pp)})
    # an out-of-range frame is an error in both
    manifest["lint"].append({"sprite": sprite_refs[0][0], "frame": 99, "project_palette": None, "expected": None})

    # ---- ramp / nearest ----------------------------------------------------------------
    hexes = ["#000000", "#ffffff", "#808080", "#ff0000", "#00ff00", "#0000ff", "#ffff00", "#ff00ff", "#00ffff", "#fa0", "#123",
             "#336699cc", "#7f7f7f", "#fe0000", "#010101"]
    hexes += ["#%06x" % rng.randrange(1 << 24) for _ in range(400)]
    for hx in hexes:
        for steps, hs, sp in [(5, 20.0, 0.32), (3, 20.0, 0.32), (2, 35.0, 0.2), (7, 10.0, 0.4), (12, 60.0, 0.5), (4, 0.0, 0.0)]:
            if rng.random() < 0.6 and (steps, hs, sp) != (5, 20.0, 0.32):
                continue
            manifest["ramp"].append({"base": hx, "steps": steps, "hue_shift": hs, "spread": sp, "expected": palette.ramp(hx, steps, hs, sp)})
    for bad_steps in (1, 13, 0):
        manifest["ramp"].append({"base": "#ff0000", "steps": bad_steps, "hue_shift": 20.0, "spread": 0.32, "expected": None})
    manifest["ramp"].append({"base": "nope", "steps": 5, "hue_shift": 20.0, "spread": 0.32, "expected": None})
    for _ in range(300):
        pal = ["#%06x" % rng.randrange(1 << 24) for _ in range(rng.randint(1, 16))]
        c = "#%06x" % rng.randrange(1 << 24)
        manifest["nearest"].append({"color": c, "palette": pal, "expected": palette.nearest(c, pal)})
    manifest["nearest"].append({"color": "#102030", "palette": ["#102030", "#102030"], "expected": 0})
    manifest["nearest"].append({"color": "#102030", "palette": [], "expected": None})

    # ---- project file -----------------------------------------------------------------
    proj = {"palette": ["#ff0000", "#00ff00"], "title": "Café \"quoted\" ☃ \U0001F600", "nested": {"a": [1, 2.5, None, True], "b": {}, "c": []}, "z": 1, "a": 2}
    with tempfile.TemporaryDirectory() as td:
        palette.save_project(Path(td), proj)
        manifest["project"] = {"data": proj, "expected_text": palette.project_path(Path(td)).read_text()}

    # ---- maps and tilesets for templates / tiled -----------------------------------------
    def load_map(p: Path):
        return tiles.Tilemap.from_dict(json.loads(p.read_text()))

    cases = []  # (label, map ref, ts ref, map obj, ts obj)
    pairs = [("Meadow", "grass_tiles"), ("base", "iso_base"), ("fantasy_meadow", "fantasy_terrain")]
    for mname, tname in pairs:
        cases.append((mname, f"fixture:maps/{mname}.json", f"fixture:{tname}.json", load_map(ART / "maps" / f"{mname}.json"), Sprite.load(ART / f"{tname}.json")))

    def mk(id_, name, type_, shape, level, x, y, w=1, h=1, points=None, props=None):
        pts = [[float(a), float(b)] for a, b in points or []]
        if pts:
            x, y = pts[0]
            w = h = 0
        elif shape == "point":
            w = h = 0
        return {"id": id_, "name": name, "type": type_, "shape": shape, "level": level, "x": float(x), "y": float(y),
                "w": w, "h": h, "points": pts, "props": props or {}}

    # ortho map with markers and a hidden layer + a roof layer
    om = copy.deepcopy(cases[2][3])
    ots = Sprite.from_dict(json.loads((ART / "fantasy_terrain.json").read_text()))
    ots.terrains[1].name = "roof_red"
    om.name = "markers_ortho"
    om.layers[0].visible = False
    om.layers.append(tiles.MapLayer("roof_red", [[-1] * om.cols for _ in range(om.rows)]))
    om.layers[-1].cells[2][3] = ots.terrains[1].source[0]
    om.markers = [
        mk(1, "spawn", "spawn", "point", 0, 1.5, 2.5, props={"team": "red", "slot": 2, "weight": 0.5, "on": True}),
        mk(2, "guard", "npc", "point", 0, 3.5, 3.5, props={"note": 'He said "hi" & <left> \'x\'\nnew', "r": 1e-05}),
        mk(3, "zone", "trigger", "rect", 0, 2.0, 3.0, 2, 3),
        mk(4, "patrol", "path", "path", 0, 0, 0, points=[[1, 1], [4, 1], [4, 4.25]]),
        mk(5, "light", "light", "rect", 0, 5.0, 5.0, 1.5, 2.5, props={"radius": 3, "color": "#fff"}),
    ]
    cases.append(("markers_ortho", put("markers_ortho_map.json", om.to_dict()), put("markers_ortho_ts.json", ots.to_dict()), om, ots))

    # iso map: three levels, markers on levels 0 and 2
    im = load_map(ART / "maps" / "base.json")
    its = Sprite.load(ART / "iso_base.json")
    im.name = "markers_iso"
    im.levels.append(copy.deepcopy(im.levels[0]))
    im.levels[1][0].visible = False
    im.markers = [
        mk(7, "door", "trigger", "rect", 0, 2.0, 2.0, 1, 1, props={"to": "town"}),
        mk(8, "top", "spawn", "point", 2, 3.5, 1.5),
        mk(9, "path", "path", "path", 2, 0, 0, points=[[0.5, 0.5], [2, 3.5]]),
    ]
    cases.append(("markers_iso", put("markers_iso_map.json", im.to_dict()), "fixture:iso_base.json", im, its))
    im2 = copy.deepcopy(im)
    im2.name = "lh_iso"
    im2.level_height = 20
    cases.append(("lh_iso", put("lh_iso_map.json", im2.to_dict()), "fixture:iso_base.json", im2, its))

    # tileset with assorted tile_props / kinds for the tsx
    pts = Sprite.from_dict(json.loads((ART / "iso_base.json").read_text()))
    pts.name = 'props <&> "x"'
    pts.tile_props["20"] = {"flag": True, "n": 3, "f": 0.25, "s": "str", "big": 1e20, "neg": -1.5}
    pts.tile_props["3"] = {"extra": "x"}
    pts.tile_kinds["20"] = "object"
    ts_ref = put("props_ts.json", pts.to_dict())

    # ---- tiled ------------------------------------------------------------------------
    tsets: dict[str, Sprite] = {}
    for p in sorted(ART.glob("*.json")):
        s = Sprite.load(p)
        if s.tile_size:
            tsets[f"fixture:{p.name}"] = s
    tsets[ts_ref] = pts
    tsets[cases[3][2]] = ots
    for ref, s in tsets.items():
        manifest["tiled"].append({"kind": "tsx", "tileset": ref, "png": "tiles.png", "expected": None})
        with tempfile.TemporaryDirectory() as td:
            out = tiles.write_tsx(s, "tiles.png", Path(td) / "a" / "x.tsx")
            manifest["tiled"][-1]["expected"] = out.read_text()
    for label, mref, tref, m, ts in cases:
        with tempfile.TemporaryDirectory() as td:
            tmx, tmj = tiles.write_tmx(m, ts, f"{label}.tsx", Path(td) / "m.tmx")
            manifest["tiled"].append({"kind": "tmx", "map": mref, "tileset": tref, "tsx": f"{label}.tsx",
                                      "expected_tmx": tmx.read_text(), "expected_tmj": tmj.read_text()})

    # ---- templates --------------------------------------------------------------------
    def tcase(**kw):
        manifest["templates"].append(kw)

    for label, mref, tref, m, ts in cases:
        regions = [(0, 0, m.cols, m.rows), (1, 1, 3, 4), (2, 0, 5, 3), (0, 2, 2, 2), (m.cols - 3, m.rows - 3, 3, 3), (1, 1, 1, 1), (3, 3, m.cols, 2)]
        lvls = [(0, 1)] + ([(0, m.level_count), (1, 1), (m.level_count - 1, 2)] if m.level_count > 1 else [])
        for (x, y, w, h) in regions:
            for (lv, n) in lvls:
                args = dict(name=f"t_{label}", x=x, y=y, w=w, h=h, level=lv, levels=n)
                try:
                    t = tiles.make_template(m, **args)
                    err = None
                except ValueError as e:
                    t, err = None, str(e)
                tcase(kind="make", map=mref, args=args, expected=t, error=err)
                if t is None:
                    continue
                for (mx, my) in ([(False, False), (True, False), (False, True), (True, True)] if m.orientation == "orthogonal" else [(False, False), (True, False)]):
                    for replace in (False, True):
                        for (px, py, pl) in [(0, 0, 0), (1, 2, 0), (m.cols - t["width"], m.rows - t["height"], 0), (m.cols - t["width"] + 1, 0, 0), (0, 0, 1), (2, 1, 2)]:
                            if rng.random() < 0.88:
                                continue
                            mm = copy.deepcopy(m)
                            targs = dict(x=px, y=py, level=pl, replace=replace, mirror_x=mx, mirror_y=my)
                            try:
                                touched = tiles.place_template(mm, ts, t, **targs)
                                err = None
                            except (ValueError, IndexError) as e:  # IndexError: mirroring a marker with points == [] (Python bug)
                                touched, err = None, str(e)
                            tcase(kind="place", map=mref, tileset=tref, template=t, args=targs, touched=touched, error=err,
                                  expected=mm.to_dict() if err is None else None)
                try:
                    pm = tiles.template_tilemap(t)
                    tcase(kind="preview", template=t, expected=pm.to_dict())
                except ValueError as e:
                    pass

    # stamping a template twice repeats markers: names must stay unique (guard, guard_2, ...)
    m, ts = om, ots
    t = tiles.make_template(m, "withmk", 0, 0, m.cols, m.rows)
    for (mx, my) in [(False, False)]:
        mm = copy.deepcopy(m)
        a1 = dict(x=0, y=0, level=0, replace=False, mirror_x=mx, mirror_y=my)
        tiles.place_template(mm, ts, t, **a1)
        tiles.place_template(mm, ts, t, **a1)
        tcase(kind="place", map=cases[3][1], tileset=cases[3][2], template=t, args=a1, touched=[0], error=None, expected=mm.to_dict(), twice=True)
    mm = copy.deepcopy(im)
    t2 = tiles.make_template(im, "isomk", 0, 0, im.cols, im.rows, 0, 3)
    tiles.place_template(mm, its, t2, 0, 0)
    tcase(kind="place", map=cases[4][1], tileset="fixture:iso_base.json", template=t2, args=dict(x=0, y=0, level=0, replace=False, mirror_x=False, mirror_y=False),
          touched=[0, 1, 2], error=None, expected=mm.to_dict(), twice=False)
    # markers without an empty "points" key (hand-edited files) can be mirrored
    m2 = copy.deepcopy(om)
    for k in m2.markers:
        if not k["points"]:
            del k["points"]
    t4 = tiles.make_template(m2, "nopoints", 0, 0, m2.cols, m2.rows)
    for (mx, my) in [(True, False), (False, True), (True, True)]:
        mm = copy.deepcopy(m2)
        a1 = dict(x=1, y=1, level=0, replace=True, mirror_x=mx, mirror_y=my)
        tiles.place_template(mm, ots, t4, **{**a1, "x": 0, "y": 0})
        tcase(kind="place", map=put("nopoints_map.json", m2.to_dict()), tileset=cases[3][2], template=t4,
              args={**a1, "x": 0, "y": 0}, touched=[0], error=None, expected=mm.to_dict(), twice=False)
    # mismatched template errors
    t3 = copy.deepcopy(t)
    t3["tileset"] = "other"
    for bad in (t3, {**t, "orientation": "isometric"}):
        mm = copy.deepcopy(m)
        try:
            tiles.place_template(mm, ts, bad, 0, 0)
            e = None
        except ValueError as ex:
            e = str(ex)
        tcase(kind="place", map=cases[3][1], tileset=cases[3][2], template=bad, args=dict(x=0, y=0, level=0, replace=False, mirror_x=False, mirror_y=False),
              touched=None, error=e, expected=None, twice=False)

    (OUT / "manifest.json").write_text(json.dumps(manifest, indent=1))
    print({k: len(v) if isinstance(v, list) else 1 for k, v in manifest.items()})
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
