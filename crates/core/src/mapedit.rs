//! Map editing rules: brushes, which layer a brush paints on, painting and erasing cells (with
//! terrain edges, wall joins and slab edges fixed up after), rooms, picking a brush from a cell,
//! and marker placement. Same behavior as the Python web editor's map tools.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use crate::autotile::{self, ensure_layer, tile_kind};
use crate::markers::make_marker;
use crate::sprite::Terrain;
use crate::walls::{retile_slabs, retile_walls, WALL_SIDES};
use crate::{Error, MapLayer, Orientation, Result, Sprite, Tilemap};

/// What a map stroke puts down.
#[derive(Clone, Debug, PartialEq)]
pub enum Brush {
    /// One tile, as is.
    Tile(i32),
    /// An autotiled terrain: edges and corners are picked from the neighbors.
    Terrain(String),
    /// An auto-joining wall from a wall set (isometric).
    Wall { set: String, side: String, kind: String },
    /// Clears these layers wherever it goes (the "Remove" brushes).
    Remove(Vec<String>),
}

impl Brush {
    pub fn label(&self) -> String {
        match self {
            Brush::Tile(t) => format!("tile #{t}"),
            Brush::Terrain(n) => n.clone(),
            Brush::Wall { set, side, kind } => format!("{set} {side} {kind}"),
            Brush::Remove(ls) => format!("remove {}", ls.join(", ")),
        }
    }
}

/// A tileset's hand-placeable tiles by group (terrain and wall-set pieces left out: those come
/// from their brushes), plus each tile's layer kind.
#[derive(Clone, Debug, Default)]
pub struct TileGroups {
    /// Opaque tiles (top-down) or floor tiles (isometric).
    pub ground: Vec<i32>,
    /// Isometric tiles marked as west/north walls by hand.
    pub walls: Vec<i32>,
    /// Decorations (top-down, with transparency) or objects (isometric).
    pub deco: Vec<i32>,
    pub kind: HashMap<i32, String>,
}

/// Every tile index used by a terrain or a wall set.
fn generated(ts: &Sprite) -> HashSet<i32> {
    let mut out = autotile::terrain_members(ts);
    out.extend(ts.wall_sets.iter().flat_map(|w| w.tiles.values().copied()));
    out
}

/// Sort a tileset's tiles into brush groups, by [`tile_kind`].
pub fn classify(ts: &Sprite) -> TileGroups {
    let mut g = TileGroups::default();
    let skip = generated(ts);
    for i in 0..ts.tile_count() as i32 {
        if skip.contains(&i) {
            continue;
        }
        let Ok(kind) = tile_kind(ts, i) else { continue };
        if kind == "empty" || kind == "shadow" {
            continue; // blank, or baked by bake_shadows (never placed by hand)
        }
        if kind == "floor" || kind == "ground" {
            g.ground.push(i);
        } else if kind.ends_with("_wall") {
            g.walls.push(i);
        } else {
            g.deco.push(i);
        }
        g.kind.insert(i, kind);
    }
    g
}

/// The layer a brush paints on when layers are picked automatically.
pub fn layer_for(ts: &Sprite, groups: &TileGroups, brush: &Brush) -> String {
    match brush {
        Brush::Terrain(n) => n.clone(),
        Brush::Remove(ls) => ls.first().cloned().unwrap_or_default(),
        Brush::Wall { side, .. } => format!("{side}_wall"),
        Brush::Tile(t) => groups
            .kind
            .get(t)
            .cloned()
            .unwrap_or_else(|| if ts.iso_floor.is_some() { "floor" } else { "ground" }.into()),
    }
}

/// The base tile of a wall brush (joins are fixed up after placing).
pub fn wall_tile(ts: &Sprite, set: &str, side: &str, kind: &str) -> Option<i32> {
    ts.wall_sets.iter().find(|w| w.name == set)?.tiles.get(&format!("{side}:{kind}:0")).copied()
}

/// The tile a brush shows under the cursor.
pub fn brush_tile(ts: &Sprite, brush: &Brush) -> Option<i32> {
    match brush {
        Brush::Tile(t) => Some(*t),
        Brush::Terrain(n) => terrain(ts, n).ok()?.tiles.get("255").copied(),
        Brush::Wall { set, side, kind } => wall_tile(ts, set, side, kind),
        Brush::Remove(_) => None,
    }
}

fn terrain<'a>(ts: &'a Sprite, name: &str) -> Result<&'a Terrain> {
    ts.terrains
        .iter()
        .find(|t| t.name == name)
        .ok_or_else(|| Error::Invalid(format!("Tileset {} has no terrain {name:?}", ts.name)))
}

/// The terrain a tile belongs to, if any.
pub fn terrain_of(ts: &Sprite, tile: i32) -> Option<&Terrain> {
    ts.terrains.iter().find(|t| t.source.contains(&tile) || t.tiles.values().any(|&v| v == tile))
}

/// The topmost visible layer with a tile at (x, y).
pub fn top_layer_at(layers: &[MapLayer], cols: usize, x: usize, y: usize) -> Option<usize> {
    (0..layers.len()).rev().find(|&li| layers[li].visible && layers[li].cells[y * cols + x] >= 0)
}

/// Index of the named layer on a level, if it exists.
pub fn layer_index(m: &Tilemap, level: usize, name: &str) -> Option<usize> {
    m.level_layers(level).iter().position(|l| l.name == name)
}

/// Re-join walls and refresh slab edges after any change on a level.
pub fn after_edit(m: &mut Tilemap, ts: &Sprite, level: usize) -> Result<()> {
    for ws in &ts.wall_sets {
        retile_walls(m, level, ws)?;
    }
    retile_slabs(m, ts, level)?;
    Ok(())
}

/// Re-pick every terrain's edge tiles on one layer.
pub fn retile_layer(m: &mut Tilemap, ts: &Sprite, level: usize, layer: usize) -> Result<()> {
    for t in &ts.terrains {
        autotile::retile(m, layer, t, true, level)?;
    }
    Ok(())
}

fn in_map(m: &Tilemap, (x, y): (i64, i64)) -> Option<(usize, usize)> {
    (x >= 0 && y >= 0 && (x as usize) < m.cols && (y as usize) < m.rows).then_some((x as usize, y as usize))
}

/// Put a brush down on `cells` of layer `layer`. Off-map cells are skipped. A Remove brush
/// clears the cells instead (on that layer).
pub fn paint(m: &mut Tilemap, ts: &Sprite, level: usize, layer: usize, brush: &Brush, cells: &[(i64, i64)]) -> Result<()> {
    if let Brush::Remove(_) = brush {
        return erase(m, ts, level, &[layer], cells);
    }
    let tile = brush_tile(ts, brush).ok_or_else(|| Error::Invalid(format!("No tile for {}", brush.label())))?;
    if tile < 0 || tile as usize >= ts.tile_count() {
        return Err(Error::Invalid(format!("Tile {tile} out of range ({} tiles)", ts.tile_count())));
    }
    let cells: Vec<(usize, usize)> = cells.iter().filter_map(|&c| in_map(m, c)).collect();
    let cols = m.cols;
    let l = m
        .level_layers_mut(level)?
        .get_mut(layer)
        .ok_or_else(|| Error::Invalid(format!("No layer {layer} on level {level}")))?;
    for &(x, y) in &cells {
        l.cells[y * cols + x] = tile;
    }
    if let Brush::Terrain(n) = brush {
        autotile::retile(m, layer, terrain(ts, n)?, true, level)?;
    }
    after_edit(m, ts, level)
}

/// Clear `cells` on the given layers, then fix the terrain edges around them.
pub fn erase(m: &mut Tilemap, ts: &Sprite, level: usize, layers: &[usize], cells: &[(i64, i64)]) -> Result<()> {
    let cells: Vec<(usize, usize)> = cells.iter().filter_map(|&c| in_map(m, c)).collect();
    let cols = m.cols;
    for &li in layers {
        let l = m
            .level_layers_mut(level)?
            .get_mut(li)
            .ok_or_else(|| Error::Invalid(format!("No layer {li} on level {level}")))?;
        for &(x, y) in &cells {
            l.cells[y * cols + x] = -1;
        }
        retile_layer(m, ts, level, li)?;
    }
    after_edit(m, ts, level)
}

/// Walls around the box from (x0, y0) to (x1, y1) (cells, inclusive, any corner order), the same
/// layout as the Python `build_room`: west walls down both sides, north walls along top and bottom.
/// `kind` "low" builds a parapet; anything else straight walls.
#[allow(clippy::too_many_arguments)]
pub fn build_room(m: &mut Tilemap, ts: &Sprite, level: usize, set: &str, kind: &str, x0: i64, y0: i64, x1: i64, y1: i64) -> Result<()> {
    let kind = if kind == "low" { "low" } else { "straight" };
    let west = wall_tile(ts, set, "west", kind).ok_or_else(|| Error::Invalid(format!("No wall set {set:?}")))?;
    let north = wall_tile(ts, set, "north", kind).ok_or_else(|| Error::Invalid(format!("No wall set {set:?}")))?;
    let (x, y, w, h) = (x0.min(x1), y0.min(y1), (x1 - x0).abs() + 1, (y1 - y0).abs() + 1);
    let wl = ensure_layer(m, ts, "west_wall", level)?;
    let nl = ensure_layer(m, ts, "north_wall", level)?;
    let cols = m.cols;
    let put = |m: &mut Tilemap, li: usize, cx: i64, cy: i64, t: i32| -> Result<()> {
        if let Some((cx, cy)) = in_map(m, (cx, cy)) {
            m.level_layers_mut(level)?[li].cells[cy * cols + cx] = t;
        }
        Ok(())
    };
    for i in 0..h {
        put(m, wl, x, y + i, west)?;
        put(m, wl, x + w, y + i, west)?;
    }
    for i in 0..w {
        put(m, nl, x + i, y, north)?;
        put(m, nl, x + i, y + h, north)?;
    }
    after_edit(m, ts, level)
}

/// The brush that would paint what's on top at (x, y): its terrain, its wall, or the tile itself.
pub fn pick(m: &Tilemap, ts: &Sprite, level: usize, x: usize, y: usize) -> Option<Brush> {
    let layers = m.level_layers(level);
    let v = layers[top_layer_at(layers, m.cols, x, y)?].cells[y * m.cols + x];
    if let Some(t) = terrain_of(ts, v) {
        return Some(Brush::Terrain(t.name.clone()));
    }
    for ws in &ts.wall_sets {
        if let Some((key, _)) = ws.tiles.iter().find(|&(_, &i)| i == v) {
            let mut parts = key.split(':');
            if let (Some(side), Some(kind)) = (parts.next(), parts.next())
                && WALL_SIDES.contains(&side)
            {
                return Some(Brush::Wall { set: ws.name.clone(), side: side.into(), kind: kind.into() });
            }
        }
    }
    Some(Brush::Tile(v))
}

/// Add an empty floor on top of an isometric map.
pub fn add_level(m: &mut Tilemap) -> Result<usize> {
    if m.orientation != Orientation::Isometric {
        return Err(Error::Invalid("Levels are for isometric maps".into()));
    }
    m.levels.push(vec![MapLayer { name: "floor".into(), cells: vec![-1; m.cols * m.rows], visible: true }]);
    Ok(m.level_count() - 1)
}

/// Cells on the line from a to b (Bresenham), both ends included.
pub fn line_cells((x0, y0): (i64, i64), (x1, y1): (i64, i64)) -> Vec<(i64, i64)> {
    let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
    let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
    let (mut x, mut y, mut err) = (x0, y0, dx + dy);
    let mut out = vec![(x, y)];
    while (x, y) != (x1, y1) {
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
        out.push((x, y));
    }
    out
}

/// Every cell of the box between two corners, inclusive.
pub fn rect_cells((x0, y0): (i64, i64), (x1, y1): (i64, i64)) -> Vec<(i64, i64)> {
    (y0.min(y1)..=y0.max(y1)).flat_map(|y| (x0.min(x1)..=x0.max(x1)).map(move |x| (x, y))).collect()
}

// --- markers ------------------------------------------------------------------------------------

fn f(k: &Value, key: &str) -> f64 {
    k[key].as_f64().unwrap_or(0.0)
}

/// The marker's level (0 if missing).
pub fn marker_level(k: &Value) -> usize {
    k["level"].as_u64().unwrap_or(0) as usize
}

/// A new marker with the next free id and a unique name ("spawn 3"), validated like the Python
/// `make_marker`. Shape "point" at (x, y), or "rect" with size (w, h). Not added to the map.
#[allow(clippy::too_many_arguments)]
pub fn new_marker(m: &Tilemap, kind: &str, shape: &str, level: usize, x: f64, y: f64, w: f64, h: f64) -> Result<Value> {
    let id = m.markers.iter().filter_map(|k| k["id"].as_i64()).max().unwrap_or(0).max(0) + 1;
    let kind = if kind.trim().is_empty() { "marker" } else { kind.trim() };
    let taken = |n: &str| m.markers.iter().any(|k| k["name"] == n);
    let mut n = id;
    let mut name = format!("{kind} {n}");
    while taken(&name) {
        n += 1;
        name = format!("{kind} {n}");
    }
    make_marker(m, id, &name, kind, shape, level as i64, x, y, w, h, None, None)
}

/// The topmost marker on a level at cell-grid point (gx, gy) (the last added wins).
pub fn marker_at(m: &Tilemap, level: usize, gx: f64, gy: f64) -> Option<usize> {
    let near = |px: f64, py: f64| (gx - px).abs() <= 0.5 && (gy - py).abs() <= 0.5;
    (0..m.markers.len()).rev().find(|&i| {
        let k = &m.markers[i];
        if marker_level(k) != level {
            return false;
        }
        match k["shape"].as_str() {
            Some("rect") => {
                let (x, y) = (f(k, "x"), f(k, "y"));
                (x..=x + f(k, "w")).contains(&gx) && (y..=y + f(k, "h")).contains(&gy)
            }
            Some("path") => k["points"]
                .as_array()
                .is_some_and(|ps| ps.iter().any(|p| near(p[0].as_f64().unwrap_or(-9.0), p[1].as_f64().unwrap_or(-9.0)))),
            _ => near(f(k, "x"), f(k, "y")),
        }
    })
}

/// Marker properties as editable text, one `key = value` per line.
pub fn props_text(props: &Map<String, Value>) -> String {
    props
        .iter()
        .map(|(k, v)| match v {
            Value::String(s) => format!("{k} = {s}"),
            other => format!("{k} = {other}"),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Parse `key = value` lines: true/false become booleans, numbers numbers, anything else text
/// (quotes optional). Blank lines are skipped.
pub fn parse_props(text: &str) -> Result<Map<String, Value>> {
    let mut out = Map::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            return Err(Error::Invalid(format!("Line {}: write key = value", n + 1)));
        };
        let (k, v) = (k.trim(), v.trim());
        if k.is_empty() {
            return Err(Error::Invalid(format!("Line {}: missing key", n + 1)));
        }
        let value = match v {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => match serde_json::from_str::<Value>(v) {
                Ok(n @ Value::Number(_)) => n,
                Ok(Value::String(s)) => Value::String(s),
                _ => Value::String(v.to_string()),
            },
        };
        out.insert(k.to_string(), value);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn load(map: &str) -> (Tilemap, Sprite) {
        let art = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/art");
        let m = Tilemap::load(&art.join("maps").join(format!("{map}.json"))).unwrap();
        let ts = Sprite::load(&art.join(format!("{}.json", m.tileset))).unwrap();
        (m, ts)
    }

    fn blank(m: &mut Tilemap) {
        for l in &mut m.layers {
            l.cells.fill(-1);
        }
        m.levels.clear();
    }

    #[test]
    fn terrain_strokes_pick_edges() {
        let (mut m, ts) = load("fantasy_meadow");
        blank(&mut m);
        let brush = Brush::Terrain("water".into());
        let g = classify(&ts);
        let li = ensure_layer(&mut m, &ts, &layer_for(&ts, &g, &brush), 0).unwrap();
        paint(&mut m, &ts, 0, li, &brush, &rect_cells((3, 3), (6, 5))).unwrap();
        let water = &ts.terrains.iter().find(|t| t.name == "water").unwrap().tiles;
        let at = |m: &Tilemap, x: usize, y: usize| m.layers[li].cells[y * m.cols + x];
        assert_eq!(at(&m, 4, 4), water["255"], "inside is the full tile");
        assert_ne!(at(&m, 3, 3), water["255"], "the corner is an edge piece");
        assert_eq!(at(&m, 2, 3), -1);
        // Erasing the middle turns its neighbors into edges.
        erase(&mut m, &ts, 0, &[li], &[(4, 4)]).unwrap();
        assert_eq!(at(&m, 4, 4), -1);
        assert_ne!(at(&m, 5, 4), water["255"]);
    }

    #[test]
    fn tiles_go_to_their_layer() {
        let (m, ts) = load("fantasy_meadow");
        let g = classify(&ts);
        assert!(!g.ground.is_empty() && !g.deco.is_empty());
        assert_eq!(layer_for(&ts, &g, &Brush::Tile(g.ground[0])), "ground");
        assert_eq!(layer_for(&ts, &g, &Brush::Tile(g.deco[0])), "deco");
        let members = autotile::terrain_members(&ts);
        assert!(g.ground.iter().chain(&g.deco).all(|t| !members.contains(t)), "terrain pieces come from their brush");
        // Picking a terrain cell gives the terrain brush back.
        let (x, y) = (0..m.cols * m.rows)
            .map(|i| (i % m.cols, i / m.cols))
            .find(|&(x, y)| terrain_of(&ts, m.layers[top_layer_at(&m.layers, m.cols, x, y).unwrap()].cells[y * m.cols + x]).is_some())
            .unwrap();
        assert!(matches!(pick(&m, &ts, 0, x, y), Some(Brush::Terrain(_))));
    }

    #[test]
    fn rooms_join_their_walls() {
        let (mut m, ts) = load("base");
        blank(&mut m);
        let set = ts.wall_sets[0].name.clone();
        build_room(&mut m, &ts, 0, &set, "straight", 2, 2, 5, 4).unwrap();
        let wl = layer_index(&m, 0, "west_wall").unwrap();
        let nl = layer_index(&m, 0, "north_wall").unwrap();
        let key = |li: usize, x: usize, y: usize| {
            let v = m.layers[li].cells[y * m.cols + x];
            ts.wall_sets[0].tiles.iter().find(|&(_, &i)| i == v).map(|(k, _)| k.clone())
        };
        // West walls at x=2 and x=6 for rows 2..=4, north walls at y=2 and y=5 for columns 2..=5.
        for y in 2..=4 {
            assert!(key(wl, 2, y).unwrap().starts_with("west:straight:"));
            assert!(key(wl, 6, y).unwrap().starts_with("west:straight:"));
        }
        for x in 2..=5 {
            assert!(key(nl, x, 2).unwrap().starts_with("north:straight:"));
            assert!(key(nl, x, 5).unwrap().starts_with("north:straight:"));
        }
        assert_ne!(key(wl, 2, 3), Some("west:straight:0".into()), "middle walls join both ways");
        assert!(matches!(pick(&m, &ts, 0, 2, 3), Some(Brush::Wall { side, kind, .. }) if side == "west" && kind == "straight"));
        // Removing a wall re-joins its neighbors.
        erase(&mut m, &ts, 0, &[wl], &[(2, 3)]).unwrap();
        assert_eq!(m.layers[wl].cells[3 * m.cols + 2], -1);
    }

    #[test]
    fn markers() {
        let (mut m, _) = load("fantasy_meadow");
        let a = new_marker(&m, "spawn", "point", 0, 3.5, 4.5, 0.0, 0.0).unwrap();
        m.markers.push(a);
        let b = new_marker(&m, "spawn", "rect", 0, 5.0, 5.0, 3.0, 2.0).unwrap();
        assert_eq!(b["name"], "spawn 2");
        assert_eq!(b["id"], 2);
        m.markers.push(b);
        assert_eq!(marker_at(&m, 0, 3.6, 4.4), Some(0));
        assert_eq!(marker_at(&m, 0, 6.0, 6.0), Some(1));
        assert_eq!(marker_at(&m, 0, 1.0, 1.0), None);
        assert!(new_marker(&m, "x", "point", 0, 99.0, 1.0, 0.0, 0.0).is_err(), "outside the map");
        let p = parse_props("dialogue = Hello there\nhp = 12\nboss = true\nnote = \"7\"").unwrap();
        assert_eq!(p["dialogue"], "Hello there");
        assert_eq!(p["hp"], 12);
        assert_eq!(p["boss"], true);
        assert_eq!(p["note"], "7");
        assert_eq!(parse_props(&props_text(&p)).unwrap()["hp"], 12);
        assert!(parse_props("oops").is_err());
    }

    #[test]
    fn grid_round_trip() {
        for name in ["fantasy_meadow", "base"] {
            let (m, ts) = load(name);
            for &(gx, gy, lv) in &[(0.25, 0.75, 0usize), (5.5, 2.5, 0), (3.1, 7.9, m.level_count() - 1)] {
                let (px, py) = crate::markers::cell_px(&m, &ts, gx, gy, lv);
                let (x, y) = crate::markers::grid_at(&m, &ts, px, py, lv);
                assert!((x - gx).abs() < 1e-9 && (y - gy).abs() < 1e-9, "{name}: {gx},{gy} -> {x},{y}");
            }
        }
    }

    #[test]
    fn lines_and_boxes() {
        assert_eq!(line_cells((0, 0), (3, 1)), vec![(0, 0), (1, 0), (2, 1), (3, 1)]);
        assert_eq!(rect_cells((2, 1), (1, 2)).len(), 4);
    }
}
