"""Golden data for crates/core/tests/autotile.rs (autotile, roof tiles, map-side helpers).

Run from the repo root:
    uv run --project ../pixel_art_generator python reference/golden_autotile.py

Writes tests/golden_autotile/manifest.json plus the sprite JSON files it references.
"""

from __future__ import annotations

import json
import random
import shutil
from pathlib import Path

from pixelforge import tiles
from pixelforge.model import GRID_CHARS, Sprite
from pixelforge.tiles import MapLayer, Tilemap

ROOT = Path(__file__).resolve().parents[1]
ART = ROOT / "tests" / "fixtures" / "art"
OUT = ROOT / "tests" / "golden_autotile"
cases: list[dict] = []
sprites: dict[str, Sprite] = {}  # ref -> sprite (never mutated; clone before use)


def fixture(name: str) -> str:
    ref = f"fixture:{name}.json"
    sprites[ref] = Sprite.load(ART / f"{name}.json")
    return ref


def synthetic(name: str, tw: int, th: int, cols: int, rows: int, layers: int, frames: int,
              iso: tuple[int, int] | None, seed: int) -> str:
    rng = random.Random(seed)
    w, h = tw * cols, th * rows
    pal = ["#112233", "#445566", "#778899", "#aabbcc", "#ddeeff", "#ff0000", "#00ff00", "#0000ff"]
    d = {
        "name": name, "width": w, "height": h, "palette": pal,
        "layers": [{"name": f"l{i}", "visible": True} for i in range(layers)],
        "durations": [100] * frames,
        "cels": ["".join(GRID_CHARS[rng.choice([0, 0, 1, 2, 3, 4, 5, 6, 7, 8])] for _ in range(w)) for _ in range(layers * frames * h)],
        "tile_size": [tw, th], "format": "pixelforge/1",
    }
    d["cels"] = [d["cels"][i * h:(i + 1) * h] for i in range(layers * frames)]
    if iso:
        d["iso_floor"] = list(iso)
    s = Sprite.from_dict(d)
    ref = f"in_{name}.json"
    (OUT / ref).write_text(json.dumps(s.to_dict()))
    sprites[ref] = s
    return ref


def fresh(ref: str) -> Sprite:
    return sprites[ref].clone()


def dump(s: Sprite, file: str) -> str:
    (OUT / file).write_text(json.dumps(s.to_dict()))
    return file


def autotile(ref: str, name: str, source: list[int], kind: str | None, tag: str) -> str:
    s = fresh(ref)
    t = tiles.generate_autotile(s, name, source, kind)
    out = dump(s, f"out_{tag}.json")
    cases.append({"op": "autotile", "input": ref, "name": name, "source": source, "kind": kind, "expected": out})
    sprites[out] = s
    return out


def roof(ref: str, tag: str, tile_ids, style, shadow, then=None) -> str:
    s = fresh(ref)
    pal = len(s.palette)
    args = dict(top=min(3, pal), mid=min(5, pal), dark=2, outline=1, style=style, shadow=shadow)
    tiles.generate_roof_tiles(s, tile_ids, **args)
    case = {"op": "roof", "input": ref, "tiles": tile_ids, **args}
    if then:
        tiles.generate_autotile(s, then[0], tile_ids, then[1])
        case["then"] = {"name": then[0], "kind": then[1]}
    case["expected"] = dump(s, f"out_{tag}.json")
    cases.append(case)
    sprites[case["expected"]] = s
    return case["expected"]


def queries(ref: str) -> None:
    s = sprites[ref]
    n = s.tile_count
    cases.append({
        "op": "queries", "tileset": ref,
        "terrain_members": sorted(tiles.terrain_members(s)),
        "layer_order": tiles.layer_order(s),
        "roof_layers": sorted(tiles.roof_layers(s)),
        "is_roof": {t.name: tiles.is_roof(t) for t in s.terrains},
        "tile_kinds": [tiles.tile_kind(s, i) for i in range(n)],
    })


def retile_cases(ts_ref: str, map_json: dict, tag: str, layer: int, level: int, terrain: str) -> None:
    ts = sprites[ts_ref]
    terr = next(t for t in ts.terrains if t.name == terrain)
    for border in (True, False):
        m = Tilemap.from_dict(json.loads(json.dumps(map_json)))
        n = tiles.retile(m, layer, ts, terr, border, level)
        cases.append({"op": "retile", "tileset": ts_ref, "map": map_json, "layer": layer, "level": level,
                      "terrain": terrain, "border": border, "count": n, "expected_map": m.to_dict()})


def synth_map(ts: Sprite, terrain: str, cols: int, rows: int, seed: int, iso: bool, levels: int = 0) -> dict:
    rng = random.Random(seed)
    terr = next(t for t in ts.terrains if t.name == terrain)
    pool = [*terr.tiles.values(), *terr.source]
    other = [i for i in range(ts.tile_count) if i not in pool][:4]

    def layer(name, density):
        return MapLayer(name, [[rng.choice(pool) if rng.random() < density else (rng.choice(other) if rng.random() < .3 else -1)
                                for _ in range(cols)] for _ in range(rows)])

    m = Tilemap("synth", "x", cols, rows, [layer("floor" if iso else "ground", .3), layer(terrain, .6)],
                "isometric" if iso else "orthogonal")
    m.levels = [[layer(terrain, .5)] for _ in range(levels)]
    return m.to_dict()


def main() -> None:
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir(parents=True)
    grass, fant, iso_base = fixture("grass_tiles"), fixture("fantasy_terrain"), fixture("iso_base")
    for ref in (grass, fant, iso_base):
        queries(ref)

    # --- autotile on fixtures (regenerate existing, add new) ---
    g1 = autotile(grass, "grass", [0, 1, 2, 3, 4], None, "grass_regen")
    g2 = autotile(grass, "dirt", [4, 3, 2, 1, 0], "path", "grass_dirt")
    f1 = autotile(fant, "water", [8, 9, 10, 11, 12], None, "fant_water")
    f2 = autotile(fant, "sand", [8, 9, 10, 11, 12], "roofish", "fant_sand")
    i1 = autotile(iso_base, "grass", [0, 1, 2, 3, 4], None, "iso_grass")
    i2 = autotile(iso_base, "dirt", [4, 3, 2, 1, 0], "x", "iso_dirt")
    for ref in (g2, f2, i2):
        queries(ref)

    # --- synthetic tilesets: multi layer/frame, odd sizes ---
    so = synthetic("so", 12, 10, 3, 2, 2, 2, None, 1)
    so8 = synthetic("so8", 8, 8, 4, 2, 1, 1, None, 2)
    si = synthetic("si", 32, 48, 3, 2, 2, 2, (32, 16), 3)
    si2 = synthetic("si2", 16, 24, 4, 2, 1, 2, (16, 8), 4)
    so_a = autotile(so, "t", [0, 1, 2, 3, 4], None, "so_t")
    so8_a = autotile(so8, "roofy", [3, 2, 1, 0, 4], None, "so8_roofy")
    si_a = autotile(si, "t", [0, 1, 2, 3, 4], "x", "si_t")
    si2_a = autotile(si2, "u", [5, 4, 3, 2, 1], None, "si2_u")
    for ref in (so_a, so8_a, si_a, si2_a):
        queries(ref)

    # --- roofs ---
    for style in ("shingles", "thatch", "slate"):
        for shadow in (None, 4):
            tag = f"{style}_{'sh' if shadow else 'no'}"
            roof(grass, f"roof_grass_{tag}", [0, 1, 2, 3, 4], style, shadow)
            roof(so, f"roof_so_{tag}", [0, 1, 2, 3, 4], style, shadow)
    r = roof(fant, "roof_fant_chain", [16, 17, 18, 19, 20], "shingles", 3, then=("roof_a", "roof"))
    queries(r)
    r2 = roof(so8, "roof_so8_chain", [0, 1, 2, 3, 4], "thatch", None, then=("roofing", None))
    queries(r2)
    roof(so, "roof_so_other", [5, 4, 3, 2, 1], "slate", None)

    # --- retile on the fixture maps ---
    for p in sorted((ART / "maps").glob("*.json")):
        mj = json.loads(p.read_text())
        ts_name = mj["tileset"]
        ts_ref = {"iso_base": iso_base, "fantasy_terrain": fant, "grass_tiles": grass}[ts_name]
        ts = sprites[ts_ref]
        m = Tilemap.from_dict(mj)
        lvls = [(0, m.layers)] + [(i + 1, lv) for i, lv in enumerate(m.levels)]
        for level, layers in lvls:
            for li, l in enumerate(layers):
                for t in ts.terrains:
                    members = set(t.tiles.values()) | set(t.source)
                    if any(c in members for row in l.cells for c in row):
                        retile_cases(ts_ref, mj, f"{p.stem}", li, level, t.name)
        # ensure_layer and level_height
        for name in ("ceiling", "shadow", "deco", "ground", "mystery", "grass", "water", "floor"):
            for level in range(m.level_count):
                mm = Tilemap.from_dict(json.loads(json.dumps(mj)))
                idx = tiles.ensure_layer(mm, ts, name, level)
                cases.append({"op": "ensure_layer", "tileset": ts_ref, "map": mj, "name": name, "level": level,
                              "expected_index": idx, "expected_map": mm.to_dict()})
        if ts.iso_floor:
            for lh in (0, 20):
                mm = dict(mj, level_height=lh)
                cases.append({"op": "level_height", "tileset": ts_ref, "map": mm,
                              "expected": tiles.level_height(Tilemap.from_dict(mm), ts)})

    # --- retile on synthetic maps / tilesets ---
    for ref, terr, iso, seed, levels in [(so_a, "t", False, 10, 0), (so8_a, "roofy", False, 11, 0),
                                         (si_a, "t", True, 12, 2), (si2_a, "u", True, 13, 1),
                                         (r, "roof_a", False, 14, 0)]:
        ts = sprites[ref]
        mj = synth_map(ts, terr, 17, 11, seed, iso, levels)
        retile_cases(ref, mj, ref, 1, 0, terr)
        retile_cases(ref, mj, ref, 0, 0, terr)
        for lv in range(1, levels + 1):
            retile_cases(ref, mj, ref, 0, lv, terr)
        for name in ("shadow", "deco", "roof_a", "t", "zzz"):
            mm = Tilemap.from_dict(json.loads(json.dumps(mj)))
            idx = tiles.ensure_layer(mm, ts, name, 0)
            cases.append({"op": "ensure_layer", "tileset": ref, "map": mj, "name": name, "level": 0,
                          "expected_index": idx, "expected_map": mm.to_dict()})

    manifest = {"cases": cases}
    (OUT / "manifest.json").write_text(json.dumps(manifest))
    print(len(cases), "cases")


if __name__ == "__main__":
    main()
