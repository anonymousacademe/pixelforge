# Game export format

`Export game` in the app (or `pixelforge-cli --dir art export -o game/assets`) writes a folder a
game loads without knowing pixelforge's editing formats. It reads the **saved** files.

```
game.json            index: maps, sprites, tilesets, start point
maps/<name>.json     one self-contained file per map (pixelforge-runtime/1)
tilesets/<name>.png  tileset images
sprites/<name>.png   sprite sheets, with sprites/<name>.json (pixelforge-sheet/1)
```

All paths inside the JSON are relative to `game.json`. Reference sprites are skipped.

## game.json (`pixelforge-game/1`)

```json
{ "format": "pixelforge-game/1",
  "maps":     { "town": "maps/town.json" },
  "sprites":  { "hero": "sprites/hero.json" },
  "tilesets": [ "tilesets/terrain.png" ],
  "start":    { "map": "town", "marker": "start" } }
```

`start` is the first `spawn` marker named `start` (or with property `start = true`), or null.

## Maps (`pixelforge-runtime/1`)

```json
{ "format": "pixelforge-runtime/1", "name": "town",
  "orientation": "orthogonal",          // or "isometric"
  "units": "cells",                     // every position below is in cells
  "size": [cols, rows],
  "tile": [tile_w, tile_h],             // tile image size in pixels
  "iso": null,                          // isometric: { floor, level_height, origin, image_size, note }
  "tileset": { "name": "terrain", "image": "tilesets/terrain.png", "columns": 8, "count": 112,
               "tiles": { "12": { "kind": "ground", "terrain": "water", "solid": true } } },
  "props": { },                         // the map's own "props", if any
  "levels": [ { "index": 0,
                "layers": [ { "name": "ground", "role": "ground", "visible": true, "data": [ ... ] } ],
                "solid": [ 0, 1, ... ] } ],
  "markers": [ ... ] }
```

- **Layer `data`** is row-major tile indices, `-1` for empty. Tile `t` is at column `t % columns`,
  row `t / columns` of the tileset image.
- **Layer `role`.** Top-down maps:
  - `ground` and `deco` draw under characters.
  - `above` (layers named "above" or "overhead") draws over characters.
  - `roof` draws over characters and hides when the player is under it.

  Isometric maps have `ground`, `shadow` (flat), then `wall_w`, `wall_n`, `object`, `ceiling`. The
  last four are sorted with characters per cell, back to front (by x + y).
- **`solid`** has 1 for every cell a character can't enter. A cell is solid if a visible layer that
  isn't a roof, above, ceiling or shadow layer has a solid tile there. A tile is solid when:
  - its tileset marks it so (Game properties in the app, `tile_props`), or
  - its terrain is marked solid (`terrain_props`), or
  - on isometric maps only, it is an object that isn't stairs or a ladder.
- **Isometric levels** also have:
  - `floor`: 1 where there is ground to stand on.
  - `edges`: walls between cells, as `{ x, y, side, kind, blocks_move, blocks_sight }`.
    - `side: "w"` is the edge between `(x-1, y)` and `(x, y)`.
    - `side: "n"` is the edge between `(x, y-1)` and `(x, y)`.
    - `kind` is one of `wall`, `door`, `window`, `low`, `lowdoor`. Doors don't block.
- **Tile properties** also carry what the Tiled export has: `wall_set`, `wall`, `passable`, and
  stairs and ladders (`climb`, `dir`, `part`, `parts`). Stairs aren't linked between levels yet.

### Markers

Markers are passed through as edited, with positions in cells:

```json
{ "id": 3, "name": "elder", "type": "npc", "shape": "point", "level": 0,
  "x": 5.5, "y": 9.5, "w": 0, "h": 0, "points": [], "props": { "sprite": "elder", "dialogue": "Welcome!" } }
```

- A point at `(3.5, 4.5)` is the center of cell `(3, 4)`.
- A `rect` covers `x .. x+w`, `y .. y+h`.
- A `path` lists `points`.

The RPG demo understands these types. The export warns about broken references.

| type | shape | props |
|---|---|---|
| `spawn` | point | Named `start`: where the game begins. Any other spawn is an arrival point for doors. |
| `door` (or `warp`) | point or box | `to_map` (map name), `to` (a marker in that map) |
| `npc` | point | `sprite`, `dialogue` (use `\|` to split pages), `facing` (up/down/left/right) |
| `chest` | point | `item`, `gold` |
| `sign` | point | `text` |
| `prop` | point | `sprite`: a standing object (tree, statue) that blocks its cell |
| `enemy` | point | `sprite`: stands on the map; walking into it starts a battle, and it stays gone once beaten |
| `encounter` | box | `enemies` (comma-separated sprite names), `rate` (chance per step, 0..1) |

## Sprite sheets (`pixelforge-sheet/1`)

```json
{ "format": "pixelforge-sheet/1", "name": "hero", "image": "sprites/hero.png",
  "frame": [16, 24], "columns": 8, "count": 16,
  "frames": [ { "x": 0, "y": 0, "w": 16, "h": 24, "duration": 120 } ],
  "anims": { "walk_down": { "from": 0, "to": 3, "mode": "forward", "loop": true, "anim": "walk", "dir": "down" } },
  "anchor": [8, 24],
  "boxes": { "hitbox": { "x": 4, "y": 2, "w": 9, "h": 14 } } }
```

- **Frames** run left to right and wrap at 2048 px.
- **Animations come from the sprite's tags.**
  - A tag named `<anim>_<dir>` is split into `anim` and `dir`. Directions are up/down/left/right
    or n/s/e/w/ne/nw/se/sw.
  - `attack`, `hurt`, `die`, `death`, `cast` and `open` play once. Everything else loops.
  - A sprite without tags gets one `idle` animation.
- **`anchor`** is the ground point in frame pixels. It comes from a slice named `pivot`, `origin`
  or `anchor` (using the slice's pivot if it has one). Without one, it is the bottom center.
- **`boxes`** are the sprite's slices on its first frame.
