# pixelforge

A native pixel-art editor for game development: sprites and animation, tilesets, and
isometric or top-down levels, with Claude as a built-in collaborator. Written in Rust with
[egui](https://github.com/emilk/egui), in the spirit of the ArtCraft apps: a pure-data
engine with a thin interface on top.

This is the Rust rewrite of the Python version (`../pixel_art_generator`). It reads and writes
the same JSON files, so an existing `art/` folder opens unchanged.

**Status: early editor.** Draw and animate sprites: pencil, eraser, line, rectangle,
ellipse, fill and color picker; palette editing; layers and frames; undo/redo; save back to
the same JSON files. Edit maps: paint autotiled terrain, tiles and decorations, build rooms of
auto-joining walls on isometric levels, erase, and place markers (spawns, doors, NPCs...) with
names and properties; layers are picked for you, or paint on one by hand. Edits made by Claude
or the Python tools appear live; if you have unsaved edits when a file changes on disk, the
app keeps yours and tells you (Save keeps them, Revert loads the file).

Turn images into pixel art: **Import image…** (or drop a PNG, JPEG or WebP on the window)
pixelizes it with a live preview, locked to the project palette or ramps if you like, and can cut
a sheet into animation frames or tiles. The settings stay in the sprite, so **Re-run pixelize**
redoes it after the source image changes. The same pipeline runs in batch from the command line.

## Run

```sh
cargo run --release -p pixelforge -- path/to/art     # or set PIXELFORGE_DIR, or run next to ./art
cargo run --release -p pixelforge-cli -- --dir path/to/art list
cargo run --release -p pixelforge-cli -- --dir path/to/art map base -o base.png --top-level 0 --scale 2
cargo run --release -p pixelforge-cli -- --dir path/to/art export -o game/assets   # for the game
cargo run --release -p pixelforge-cli -- --dir path/to/art pixelize hero.png --preset char16x24 --palette project
cargo run --release -p pixelforge-cli -- --dir path/to/art pixelize sheet.png -o walk.json --slice auto --size 16x24
cargo run --release -p pixelforge-cli -- --dir path/to/art pixelize grass.png --preset tile16 --ramp project
cargo run --release -p pixelforge-cli -- --dir path/to/art assets list --tag enemy
cargo run --release -p pixelforge-cli -- --dir path/to/art generate character "knight in silver armour" --anim walking --anim "idle breathing"
cargo run --release -p pixelforge-cli -- --dir path/to/art generate tileset --base "short grass" --painted "pond water" --terrain water
cargo run --release -p pixelforge-cli -- --dir path/to/art generate kit village.txt --estimate
cargo run --release -p pixelforge-cli -- --dir path/to/art assets sheet --tag village -o sheet.png
cargo run --release -p pixelforge-cli -- --dir path/to/art assets rename slime "green slime"   # maps follow
```

**Assets.** The Assets button shows every sprite, tileset and map as a thumbnail grid
(animated on hover) with search and filters by kind, tag, status, source and "not used by maps".
Selecting one shows its size, animations, status (placeholder / draft / final), source, terms
of use and tags, which maps use it (markers, encounters, doors, tilesets), and broken
references. Rename updates every map that refers to the asset; Delete moves it to the
workspace's `.trash/` folder after warning about maps that use it. The metadata is stored in each
file under `"asset"`. `pixelforge-cli assets list | show | set | check | rename | delete` does the
same from the command line (`check` fails on broken references, for scripts).

**Generate (PixelLab).** "Generate…" makes art with [PixelLab](https://www.pixellab.ai) straight
into the workspace: an **image** (prop, item, creature), a **character** facing 4 or 8 ways with
template animations (walk, idle, run, attacks; east is mirrored from west to save generations),
a **tileset** (a base fill plus one auto-tiling terrain, converted from PixelLab's corner tiles,
with collision set), or an **animation** of one of your sprites. Results are locked to the
project palette if there is one, get a feet pivot and direction tags (`walk_down`, `idle_left`,
...), and record their request, PixelLab ids, cost, source and terms, so the Assets view can
**Regenerate** them. The dialog shows your balance and each run's estimated cost and asks first
above a limit (10 generations by default; `.pixelforge/generate.json`). What each run cost is
logged in `.pixelforge/generations.jsonl` (`pixelforge-cli generate log`). The API key is read from
`PIXELLAB_API_KEY` or `~/.config/pixelforge/pixellab_key` and only sent to PixelLab's API. The
`pixelforge-gen` crate keeps providers behind one interface, so others can be added.

**Styles and kits.** For a set of assets that look like one game:
- A **style** (`.pixelforge/style.json`) holds words added to every description, a palette every
  result is locked to, and the view, outline, detail and sizes new requests start from. The
  Generate dialog shows it and starts from it. Keep the style's words about the look (colours,
  shading, contrast), not about things: "warm torchlight accents" put flames on every prop.
- A **kit** is a plain-text list (examples: a cozy village, a dark dungeon and a side-view platformer in [examples/kits](examples/kits)) of everything a game needs, one asset per line
  (`character hero anims=walk,idle: young farmer in a straw hat`). `pixelforge-cli generate kit
  list.txt` shows the total cost, then makes the assets in order, tagged with the list's name and
  marked draft. Already-made assets are skipped, so a stopped run carries on where it left off.
  `terrain` lines add a path or farm soil to a tileset made earlier, on the same grass.
- **Kinds and scale.** Kit lines say what each image is: `prop`, `building`, `item` or
  `creature`. The style adds that kind's words (a single object, no ground, no background) and
  sizes it in character frames (`creature hen scale=0.5`, `building cottage` is 3 characters
  wide by default). Buildings use PixelLab's map objects, which draw them front-on instead of
  as isometric dioramas. Styles can override each kind's words, view and default scale.
- **Automatic checks.** Every generated image is checked for a background that should be
  transparent, a subject cut off at the edges (or standing on its own patch of ground), and a
  subject drawn much smaller than its canvas. Flagged assets are tagged `needs-fix` and listed
  after a kit run; `generate kit list.txt --redo cat,cottage` makes them again (the old ones go
  to the workspace's `.trash`), and `generate check` re-runs the checks for free.
- **Side view.** `platform ground: stone bricks / grass` makes platformer ground (PixelLab's
  sidescroller tiles, auto-tiling, solid, on transparent sky), `character hero dirs=2` faces
  left and right only, and `animate hero_jump from=hero pose=idle_right tag=jump: jumps` starts
  an animation from a chosen frame. A style with `"view": "side"` draws props and buildings
  from the side too.
- **Better models.** Images and tilesets can use PixelLab's better models: `pro` makes a set
  of candidates to pick from (64 for a 32 px image, for 10 generations; a pro tileset is 15),
  `flash` one better image (5–9). `style=chest,altar` makes it copy the look of assets already in
  the workspace (`prop bones scale=0.75 pro style=chest: pile of skulls`). The checks pick the
  first candidate that passes; pick another in the Assets view, or with `generate candidates
  bones -o c.png` and `generate pick bones 9`. A good way to spend: draft everything cheaply,
  then remake the assets you'll keep with `pro` and your best assets as the style.
- `pixelforge-cli assets sheet --tag <kit> -o sheet.png` draws the whole set on one labelled
  sheet for review, bottom-aligned, with a faded character next to every prop to compare sizes. In the app, filter the Assets view by the kit's tag, then mark each asset
  final or Regenerate it.
- [docs/asset-contract.md](docs/asset-contract.md) lists the conventions game code can rely on
  (names, `walk_down`-style tags, feet pivots, terrains by name, collision as data), so a game's
  mechanics can be built first and its art swapped later.

**Game export.** "Export game" in the app (or `pixelforge-cli export`) writes `game.json`,
one self-contained JSON per map (layer roles, collision, wall edges, markers), tileset PNGs and
sprite sheets with animations. Mark what blocks movement in a tileset's Game properties.
Markers follow RPG conventions (`spawn` named `start`, `door` with `to_map`/`to`, `npc`,
`chest`, `sign`, `encounter` boxes) and the export warns about broken links. Format:
[docs/game-format.md](docs/game-format.md).

`pixelize --help` lists the options: presets (`tile16`, `char16x24`, `char32`, ...), source kind
(illustration, pixel-styled, sketch, texture, true pixels), size, pixel grid, palette
(own colours, the project palette, a built-in one, another sprite's), ramps, background,
outline, cleanup, dither, crop and sheet slicing (`grid:4x2`, `auto`).

Keys (close to Aseprite's):

| | |
|---|---|
| Draw | left button = 1st color, right button = 2nd color, `Alt`+click picks a color |
| Tools | `B` pencil, `E` eraser, `L` line, `U` rectangle, `O` ellipse, `G` fill, `I` picker, `X` swap colors |
| Edit | `Ctrl+Z` undo, `Ctrl+Shift+Z`/`Ctrl+Y` redo, `Ctrl+S` save |
| View | `Space`+drag or middle-drag pans, scroll zooms, `F` fit, `1` actual size, `+`/`-`, `Ctrl+G` pixel grid |
| Animation | `Enter` play/pause, `←`/`→` (or `,`/`.`) frames |
| Maps | `B` paint, `U` box (fill, or a room with a wall brush), `E` erase top tile, `I` pick a brush, `M` markers; right button removes what the brush paints; `Alt`+click picks; `Delete` removes the selected marker; `PgUp`/`PgDn` levels |

## RPG demo (LÖVE)

`game/` is a small top-down RPG that plays what pixelforge exports. You walk on a grid, talk to
NPCs, read signs, open chests, take doors between maps, and fight turn-based battles in encounter
zones. Everything you meet is placed as markers in the editor. Its art is a pixelforge workspace
in `game/art`.

The hero, villager, slime, bat, chest, tree and signpost sprites were generated with
[PixelLab](https://www.pixellab.ai) and cleaned up (palette lock, downscale, outline) with
pixelforge's pipeline, as was the terrain tileset (`pixellab_terrain`: grass, dirt path, water;
its rocks, bushes, flowers and lily pads are pixelforge demo art locked to its palette). Per PixelLab's terms, please
don't use those sprites to train AI models.

```sh
game/build.sh && love game     # export game/art to game/assets, then play (arrows/WASD, Space)
game/test/run.sh [shots-dir]   # scripted playthrough with screenshots; needs love 11.5 and a display
```

## Layout

| Crate | What |
|---|---|
| `crates/core` | Documents (sprites, tilesets, tilemaps, JSON load/save), asset index and metadata, and the engine: drawing ops, autotiling and roofs, iso geometry and wall sets, map editing rules, cutaway, lint, palette ramps, templates, markers, Tiled export, and image-to-pixel-art (`pixelize`). No UI. |
| `crates/render` | Sprite compositing and map drawing (orthogonal, isometric with levels, cutaway, shadows, lighting, markers) to RGBA; PNG/JPEG/WebP decoding; the game export. |
| `crates/gen` | AI art providers (PixelLab) over HTTP, behind a swappable transport. |
| `apps/pixelforge` | The desktop app (egui). |
| `apps/pixelforge-cli` | Command line: list, render, export, pixelize, assets, generate. Will host the MCP server. |
| `game` | The LÖVE RPG demo (Lua) and its art. |

Not ported yet: the character/figure renderer, the MCP server, the map editor's stairs brush
and templates, and stairs links in the game export. Next: stairs in the export and live reload
into the game.

## Tests

```sh
cargo test
```

- `crates/core/tests/roundtrip.rs`: every fixture loads and saves back unchanged.
- `crates/render/tests/golden.rs`: renders must match the Python version **pixel for pixel**.
  The reference images in `tests/golden/` come from `reference/make_golden.py`; regenerate with
  `uv run --project ../pixel_art_generator python reference/make_golden.py` after adding cases.
- `crates/*/tests/{autotile,walls,lighting,lint_export}.rs`: each ported module against
  Python outputs in `tests/golden_<area>/`, made by `reference/golden_<area>.py` (same command).
- `crates/render/tests/export.rs`: the game export on a copy of the fixtures with RPG markers.
- `crates/core/tests/pixelize_sketch.rs`: sketch mode against the Python `pixelize` on 16
  cases, exactly (`reference/golden_pixelize.py`).
- `crates/core/tests/pixelize.rs`: the rest of the pipeline on images made from the demo art by
  `reference/make_pixelize_fixtures.py` (`tests/fixtures/pixelize/`): pixel-grid recovery from
  fake pixel art, gradient backdrops, tiles, ramps, palette lock, sheets.
- `apps/pixelforge-cli/tests/pixelize.rs`: the `pixelize` command end to end.
- `apps/pixelforge/tests/pixelize.rs`: the import dialog off-screen: import, re-run, project
  palette, sheets, grid.
- `apps/pixelforge/tests/ui.rs`: drives the app off-screen and saves screenshots
  (to `$PF_SHOTS`, default `/tmp/pixelforge-ui`).
- `crates/core/tests/assets.rs` and `apps/pixelforge/tests/assets.rs`: the asset index, metadata,
  rename and delete on a copy of the RPG demo's art, in core and in the Assets view.
- `crates/gen/tests/pixellab.rs` and `apps/pixelforge/tests/generate.rs`: every generation mode
  against a fake PixelLab (job polling, image URLs, the one-job-at-a-time fallback, the ledger), and
  the Generate dialog with a fake provider. They spend nothing.
- `apps/pixelforge/tests/edit.rs` and `mapedit.rs`: draw on a sprite and edit maps with the
  mouse off-screen (terrain, walls, erasing, markers), undo, redo and save, on a temporary copy
  of the fixtures.

Fixtures in `tests/fixtures/art/` are copies of the Python repo's committed demo art.

## License

MIT. See [LICENSE](LICENSE).
