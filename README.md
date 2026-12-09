# pixelforge

A native pixel-art editor for game development: sprites and animation, tilesets, and
isometric or top-down levels, with Claude as a built-in collaborator. Written in Rust with
[egui](https://github.com/emilk/egui), in the spirit of the ArtCraft apps: a pure-data
engine with a thin interface on top.

This is the Rust rewrite of the Python version (`../pixel_art_generator`). It reads and writes
the same JSON files, so an existing `art/` folder opens unchanged.

**Status: phase 0.** A viewer: browse a folder, look at sprites (layers, animation playback,
palette) and maps (isometric levels, roofs), zoom and pan, and see edits made by Claude or
the Python tools appear live. It never writes to your files yet.

## Run

```sh
cargo run --release -p pixelforge -- path/to/art     # or set PIXELFORGE_DIR, or run next to ./art
cargo run --release -p pixelforge-cli -- --dir path/to/art list
cargo run --release -p pixelforge-cli -- --dir path/to/art map base -o base.png --top-level 0 --scale 2
```

Viewer keys: drag to pan, scroll to zoom, `F` fit, `1` actual size, `+`/`-` zoom, `G` pixel grid,
`Space` play/pause, `←`/`→` frames, `PgUp`/`PgDn` levels.

## Layout

| Crate | What |
|---|---|
| `crates/core` | Documents: sprites, palettes, tilesets, tilemaps; JSON load/save. No UI, no rendering. |
| `crates/render` | Sprite compositing and map drawing (orthogonal, isometric with levels) to RGBA. |
| `apps/pixelforge` | The desktop app (egui). |
| `apps/pixelforge-cli` | Command line: list, render. Will host batch export and the MCP server. |

More crates arrive as the port proceeds (raster tools, tiles/autotiling, generators, lint,
formats, a command registry shared by the UI, CLI and MCP server).

## Tests

```sh
cargo test
```

- `crates/core/tests/roundtrip.rs`: every fixture loads and saves back unchanged.
- `crates/render/tests/golden.rs`: renders must match the Python version **pixel for pixel**.
  The reference images in `tests/golden/` come from `reference/make_golden.py`; regenerate with
  `uv run --project ../pixel_art_generator python reference/make_golden.py` after adding cases.
- `apps/pixelforge/tests/ui.rs`: drives the app off-screen and saves screenshots
  (to `$PF_SHOTS`, default `/tmp/pixelforge-ui`).

Fixtures in `tests/fixtures/art/` are copies of the Python repo's committed demo art.

## License

MIT OR Apache-2.0.
