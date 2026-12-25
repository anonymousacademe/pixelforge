# Asset contract

What game code may rely on about art, so mechanics can be built with placeholder art and a whole
art set (a style kit) swapped in later without code changes. Generated assets follow it
automatically; hand-made ones should too.

## Names

- An asset's role comes from its **name**, not its look: `hero`, `baker`, `hen`, `barrel`,
  `village_ground`. A new kit that wants to replace another uses the same names.
- Names are lowercase letters, digits and `_` (`pixelforge-cli assets check` finds broken ones).

## Characters

- **Animations are tags named `<anim>_<dir>`**: `walk_down`, `idle_left`, `run_up`.
  - Directions: `down`, `up`, `left`, `right`, and for 8-way characters `down_left`,
    `down_right`, `up_left`, `up_right`. Side-view characters have only `left` and `right`.
  - Common animations: `walk`, `idle`, `run`. A character without `idle` gets a one-frame
    `idle_<dir>` per direction.
  - Games look up `<anim>_<dir>`, then `<anim>`, then `idle_<dir>`, then `idle` (as the demo's
    `Assets.pickAnim` does), so a missing animation degrades instead of failing.
- **Every frame is the same size** within a sprite. Sizes can differ between kits, so draw by the
  pivot, not the top-left corner.
- **The pivot is the feet**: a slice named `pivot` (one pixel). Place the pivot on the point
  where the character stands: the bottom centre of its map cell for a top-down game.
- Frame times are stored per frame (idle 150 ms, run 80 ms, others 100 ms).

## Props, items and creatures

- One sprite each. Still images have one frame. Animated ones have a tag (`peck`, `idle`, `open`).
- They have the same `pivot` slice at their base, so props of any size stand on their cell.
- Items are square (16 px in the kits). Props and creatures are any size.

## Tilesets

- **Tile 0 is the base fill** (grass, floor) that a map's ground layer is filled with.
- Painted terrains are **auto-tiling terrains, found by name** (`water`, `path`, `soil`). Maps
  store tile indices, but editors and generators find tiles through the terrain names, so a kit's
  tileset should offer the same terrain names as the one it replaces.
- Side-view platforms are the same kind of tileset: tile 0 is empty sky and the painted terrain
  (`ground` unless named otherwise) is the platforms, marked solid.
- **Collision is data, not code**: a terrain or tile marked solid (`terrain_props`,
  `tile_props`) blocks movement. Exported maps carry a per-cell `solid` grid.
- Tile size is the same for every tileset in a kit (16 px in the kits).

## Palettes

- Everything in a kit is locked to the kit's palette (`.pixelforge/style.json`), so effects that
  recolour (damage flashes, night tints, palette swaps) work the same on every asset.

## Where this is checked

- `pixelforge-cli assets check`: missing tilesets, enemies and doors referenced by maps.
- The game export warns about tilesets where nothing blocks movement.
