//! Auto-joining isometric wall sets: generating every wall variant into a tileset, picking each
//! wall's join variant on a map, cutaway views and the slab edges under upper floors.
//! Ported from the wall-set section of the Python version's `tiles.py`.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use crate::iso::{self, FaceColors, IsoBox, Opening, PaintOptions, Side, Textures};
use crate::ops::Canvas;
use crate::sprite::{Cel, WallSet};
use crate::tilemap::{MapLayer, Tilemap};
use crate::{Error, Result, Sprite};

/// The back edges a wall can stand on.
pub const WALL_SIDES: [&str; 2] = ["west", "north"];
/// Full-height wall kinds.
pub const WALL_KINDS: [&str; 3] = ["straight", "door", "window"];
/// Cutaway stubs, swapped in for walls in front of rooms when rendering.
pub const LOW_KINDS: [&str; 2] = ["low", "lowdoor"];
/// An upper floor's exposed edge, hung on the ceiling below.
pub const SLAB_KEYS: [&str; 3] = ["slab:e", "slab:s", "slab:es"];
/// Join bit: the wall's back (top-corner) end meets another wall.
pub const BACK: u8 = 1;
/// Join bit: the wall's front end meets another wall.
pub const FRONT: u8 = 2;

/// Every key a complete wall set has, in the order new tiles are laid out.
pub fn wall_set_keys() -> Vec<String> {
    let mut keys = Vec::new();
    for s in WALL_SIDES {
        for k in WALL_KINDS.iter().chain(&LOW_KINDS) {
            for j in 0..4 {
                keys.push(format!("{s}:{k}:{j}"));
            }
        }
    }
    keys.extend(["post", "post_low"].into_iter().chain(SLAB_KEYS).map(String::from));
    keys
}

/// Full height or low cutaway stub; walls only join walls of the same class.
#[derive(Clone, Copy, PartialEq, Eq)]
enum WallClass {
    Full,
    Low,
}

fn wall_class(key: &str) -> WallClass {
    if key.split(':').nth(1).is_some_and(|k| LOW_KINDS.contains(&k)) { WallClass::Low } else { WallClass::Full }
}

/// The key's side if it's a wall (not a post or slab).
fn is_wall_key(key: &str) -> bool {
    key.split(':').next().is_some_and(|s| WALL_SIDES.contains(&s))
}

fn tile_of(ws: &WallSet, key: &str) -> Result<i32> {
    ws.tiles.get(key).copied().ok_or_else(|| Error::Invalid(format!("Wall set {} has no {key} tile; regenerate it", ws.name)))
}

fn key_of(ws: &WallSet) -> HashMap<i32, &str> {
    ws.tiles.iter().map(|(k, &i)| (i, k.as_str())).collect()
}

fn style_int(style: &Map<String, Value>, key: &str) -> Result<i64> {
    style.get(key).and_then(Value::as_i64).ok_or_else(|| Error::Invalid(format!("Wall style needs an integer {key:?}")))
}

/// `dict.setdefault` for an integer style field.
fn style_default(style: &mut Map<String, Value>, key: &str, default: i64) -> Result<i64> {
    style.entry(key).or_insert(Value::from(default));
    style_int(style, key)
}

// TODO(merge): dedupe with sprite::Sprite::resize (Python Sprite.resize)
fn resize(s: &mut Sprite, width: usize, height: usize) -> Result<()> {
    if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) {
        return Err(Error::Invalid("Width and height must be between 1 and 4096".into()));
    }
    for layer in &mut s.cels {
        for cel in layer.iter_mut() {
            let mut px = vec![0u8; width * height];
            for y in 0..height.min(s.height) {
                let n = width.min(s.width);
                px[y * width..y * width + n].copy_from_slice(&cel.pixels[y * s.width..y * s.width + n]);
            }
            *cel = Cel { pixels: px };
        }
    }
    s.width = width;
    s.height = height;
    Ok(())
}

/// Draw every wall variant for an iso tileset. A joined end is painted with its neighbor as
/// unpainted context, so it gets no outline and the pieces read as one continuous wall. Also
/// draws low cutaway variants and the slab edges that give upper floors their thickness.
///
/// `style` holds at least `height` and `thickness` (px); optional `door` / `window` openings,
/// `texture_scale`, `low` (stub height) and `slab` (slab thickness). The last two are filled in
/// with their defaults and the style is stored on the set. Regenerating an existing set redraws
/// its tiles in place and appends any variants it lacks.
pub fn generate_wall_set<'a>(
    s: &'a mut Sprite,
    name: &str,
    style: Map<String, Value>,
    colors: &FaceColors,
    outline: Option<u8>,
    highlight: Option<u8>,
    textures: &Textures,
) -> Result<&'a WallSet> {
    let not_iso = || Error::Invalid(format!("{} is not an isometric tileset", s.name));
    let (tw, th, cols, rows) = s.tile_grid().ok_or_else(not_iso)?;
    let [fw, fh] = s.iso_floor.ok_or_else(not_iso)?;
    let wi = match s.wall_sets.iter().position(|w| w.name == name) {
        Some(i) => i,
        None => {
            s.wall_sets.push(WallSet { name: name.into(), style: Value::Object(style.clone()), tiles: Default::default() });
            s.wall_sets.len() - 1
        }
    };
    // New sets, or sets made before a variant existed.
    let missing: Vec<String> = wall_set_keys().into_iter().filter(|k| !s.wall_sets[wi].tiles.contains_key(k)).collect();
    if !missing.is_empty() {
        let start = cols * rows;
        resize(s, s.width, s.height + missing.len().div_ceil(cols) * th)?;
        for (i, k) in missing.into_iter().enumerate() {
            s.wall_sets[wi].tiles.insert(k, (start + i) as i32);
        }
    }
    let mut style = style;
    let (fw, fh, th_i) = (fw as i64, fh as i64, th as i64);
    let u = fw / 4; // grid units along a cell edge
    let (h, thick) = (style_int(&style, "height")?, style_int(&style, "thickness")?);
    let low = style_default(&mut style, "low", (2 * thick).max(6))?;
    let scale = style.get("texture_scale").and_then(Value::as_i64).unwrap_or(1);
    let opening = |k: &str| style.get(k).filter(|v| !v.is_null()).map(Opening::from_json).transpose();
    let (door, window) = (opening("door")?, opening("window")?);
    // Python walks the set's dict in insertion order; tile index order is the same for every set
    // this tool lays out (and only matters if a tall wall spills into the tile above).
    let mut order: Vec<(String, i32)> = s.wall_sets[wi].tiles.iter().map(|(k, &i)| (k.clone(), i)).collect();
    order.sort_by_key(|(_, i)| *i);
    let width = s.width;
    for (key, tile) in order {
        let (ox, oy) = s.tile_origin(tile.max(0) as usize).ok_or_else(|| Error::Invalid(format!("Tile {tile} is out of range")))?;
        for layer in &mut s.cels {
            for cel in layer.iter_mut() {
                for y in oy..oy + th {
                    cel.pixels[y * width + ox..y * width + ox + tw].fill(0);
                }
            }
        }
        let f = iso::floor_box(fw, fh, th_i, ox as i64, oy as i64);
        if let Some(edges) = key.strip_prefix("slab:") {
            let slab = style_default(&mut style, "slab", 4)?;
            paint_slab(&mut s.cels[0], width, &f, edges, th_i - fh, slab, colors, outline);
            s.tile_kinds.insert(tile.to_string(), "ceiling".into());
            continue;
        }
        let (boxes, context, tex_box) = if key.starts_with("post") {
            (vec![IsoBox::new(f.x, f.y, thick, thick, if key == "post_low" { low } else { h })], vec![], None)
        } else {
            let parts: Vec<&str> = key.split(':').collect();
            let [side, kind, joins] = parts[..] else {
                return Err(Error::Invalid(format!("Bad wall key {key:?}")));
            };
            let side: Side = side.parse()?;
            let joins: u8 = joins.parse().map_err(|_| Error::Invalid(format!("Bad wall key {key:?}")))?;
            let wh = if LOW_KINDS.contains(&kind) { low } else { h };
            let wall = iso::wall_box(side, fw, fh, th_i, wh, thick, ox as i64, oy as i64);
            let open = match kind {
                "door" => door,
                "window" => window,
                "lowdoor" => Some(
                    door.map(|d| Opening { height: low, ..d })
                        .ok_or_else(|| Error::Invalid("A low door needs the style's door opening".into()))?,
                ),
                _ => None,
            };
            let boxes = match open {
                Some(o) => iso::wall_segments(&wall, side, &[o])?,
                None => vec![wall],
            };
            // Neighbors along the wall. West: cell (x, y-1) behind, (x, y+1) in front;
            // north: (x-1, y) behind, (x+1, y) in front.
            let (back, front) = match side {
                Side::West => (
                    IsoBox::new(wall.x + 2 * u, wall.y - u, wall.a, wall.b, wh),
                    IsoBox::new(wall.x - 2 * u, wall.y + u, wall.a, wall.b, wh),
                ),
                Side::North => (
                    IsoBox::new(wall.x - 2 * u, wall.y - u, wall.a, wall.b, wh),
                    IsoBox::new(wall.x + 2 * u, wall.y + u, wall.a, wall.b, wh),
                ),
            };
            let mut context = Vec::new();
            if joins & BACK != 0 {
                context.push((0, back));
            }
            if joins & FRONT != 0 {
                context.push((boxes.len(), front));
            }
            (boxes, context, Some(wall))
        };
        let opts = PaintOptions { outline, highlight, textures: textures.clone(), scale, tex_box, context, soft_base: true };
        if let Some(layer) = s.cels.first_mut() {
            for cel in layer.iter_mut() {
                iso::paint_boxes(&mut Canvas::new(width, &mut cel.pixels), &boxes, colors, &opts);
            }
        }
        let kind = if key.starts_with("post") { "west_wall".to_string() } else { format!("{}_wall", key.split(':').next().unwrap_or("")) };
        s.tile_kinds.insert(tile.to_string(), kind);
    }
    let ws = &mut s.wall_sets[wi];
    ws.style = Value::Object(style);
    Ok(ws)
}

/// The thickness under an upper floor's exposed edges ('e' = its +x side, 's' = its +y side),
/// drawn at the top of the cell below it so the floor above sits on it.
#[allow(clippy::too_many_arguments)]
fn paint_slab(cels: &mut [Cel], width: usize, f: &IsoBox, edges: &str, lift: i64, thick: i64, colors: &FaceColors, outline: Option<u8>) {
    let b = IsoBox::new(f.x, f.y - (lift - thick), f.a, f.b, thick);
    let (lx, rx) = (b.ground()[3].0, b.ground()[1].0);
    let mut pix: HashMap<iso::Point, u8> = HashMap::new();
    for (face, edge) in [(iso::Face::Left, 's'), (iso::Face::Right, 'e')] {
        if !edges.contains(edge) {
            continue;
        }
        for p in b.face(face).map(|poly| iso::raster(&poly)).unwrap_or_default() {
            if (lx + 1..=rx - 2).contains(&p.0) {
                // same trim as paint_boxes, under the floor tile's tips
                pix.insert(p, colors.get(face));
            }
        }
    }
    for cel in cels {
        let mut canvas = Canvas::new(width, &mut cel.pixels);
        for (&(x, y), &c) in &pix {
            let c = match outline {
                Some(o) if !pix.contains_key(&(x, y + 1)) => o,
                _ => c,
            };
            canvas.put(x, y, c);
        }
    }
}

fn level_layers_mut(m: &mut Tilemap, level: usize) -> Result<&mut Vec<MapLayer>> {
    let n = m.levels.len();
    match level {
        0 => Ok(&mut m.layers),
        l if l <= n => Ok(&mut m.levels[l - 1]),
        _ => Err(Error::Invalid(format!("No level {level}; map has levels 0..{n}"))),
    }
}

fn level_layers(m: &Tilemap, level: usize) -> Result<&[MapLayer]> {
    if level > m.levels.len() {
        return Err(Error::Invalid(format!("No level {level}; map has levels 0..{}", m.levels.len())));
    }
    Ok(m.level_layers(level))
}

/// Index of the last layer with this name (Python builds `{name: layer}`, so the last wins).
fn layer_named(layers: &[MapLayer], name: &str) -> Option<usize> {
    layers.iter().rposition(|l| l.name == name)
}

/// Pick each wall's join variant from its neighbors and add/remove corner posts on a level.
/// Walls only join walls of the same class (full height or low cutaway stubs). Returns walls
/// updated.
pub fn retile_walls(m: &mut Tilemap, level: usize, ws: &WallSet) -> Result<usize> {
    let (cols, rows) = (m.cols, m.rows);
    retile_wall_layers(level_layers_mut(m, level)?, cols, rows, ws)
}

/// retile_walls on a set of layers that need not belong to a map (used for cutaway views).
pub fn retile_wall_layers(layers: &mut [MapLayer], cols: usize, rows: usize, ws: &WallSet) -> Result<usize> {
    let key_of = key_of(ws);
    let (wl, nl) = (layer_named(layers, "west_wall"), layer_named(layers, "north_wall"));
    let post = tile_of(ws, "post")?;
    let post_low = ws.tiles.get("post_low").copied();
    let is_post = |t: i32| t == post || Some(t) == post_low;
    let (c, r) = (cols as i64, rows as i64);
    let get = |layers: &[MapLayer], li: Option<usize>, x: i64, y: i64| -> Option<&str> {
        let li = li?;
        if !(0 <= x && x < c && 0 <= y && y < r) {
            return None;
        }
        key_of.get(&layers[li].cells[(y * c + x) as usize]).copied().filter(|k| is_wall_key(k))
    };
    let has = |layers: &[MapLayer], li, x, y, class: Option<WallClass>| {
        get(layers, li, x, y).is_some_and(|k| class.is_none_or(|cl| wall_class(k) == cl))
    };
    let mut changed = 0;
    for y in 0..r {
        for x in 0..c {
            let i = (y * c + x) as usize;
            if let Some(k) = get(layers, wl, x, y) {
                let cl = Some(wall_class(k));
                let w = |x, y| has(layers, wl, x, y, cl);
                let n = |x, y| has(layers, nl, x, y, cl);
                let j = (if w(x, y - 1) || n(x, y) || n(x - 1, y) { BACK } else { 0 })
                    | (if w(x, y + 1) || n(x, y + 1) || n(x - 1, y + 1) { FRONT } else { 0 });
                let t = tile_of(ws, &format!("west:{}:{j}", k.split(':').nth(1).unwrap_or("")))?;
                if let Some(wl) = wl {
                    layers[wl].cells[i] = t;
                }
                changed += 1;
            }
            if let Some(k) = get(layers, nl, x, y) {
                let cl = Some(wall_class(k));
                let w = |x, y| has(layers, wl, x, y, cl);
                let n = |x, y| has(layers, nl, x, y, cl);
                let j = (if n(x - 1, y) || w(x, y) || w(x, y - 1) { BACK } else { 0 })
                    | (if n(x + 1, y) || w(x + 1, y) || w(x + 1, y - 1) { FRONT } else { 0 });
                let t = tile_of(ws, &format!("north:{}:{j}", k.split(':').nth(1).unwrap_or("")))?;
                if let Some(nl) = nl {
                    layers[nl].cells[i] = t;
                }
                changed += 1;
            }
        }
    }
    // Corner posts: where a wall from above (west wall ending here) and one from the left (north
    // wall ending here) meet at a grid point, their thickness leaves a square gap; fill it.
    // (Without a west_wall layer no post is ever needed, so none is created.)
    let Some(wl) = wl else { return Ok(changed) };
    for y in 0..r {
        for x in 0..c {
            let i = (y * c + x) as usize;
            let w = |x, y, cl| has(layers, Some(wl), x, y, cl);
            let n = |x, y, cl| has(layers, nl, x, y, cl);
            let need = !w(x, y, None) && !n(x, y, None) && w(x, y - 1, None) && n(x - 1, y, None);
            let cell = layers[wl].cells[i];
            if need {
                let low = w(x, y - 1, Some(WallClass::Low)) && n(x - 1, y, Some(WallClass::Low));
                if cell < 0 || is_post(cell) {
                    layers[wl].cells[i] = match post_low {
                        Some(pl) if low => pl,
                        _ => post,
                    };
                }
            } else if is_post(cell) {
                layers[wl].cells[i] = -1;
            }
        }
    }
    Ok(changed)
}

/// Cells enclosed by walls (doors count as walls): everything not reachable from off-map.
pub fn interior_cells(m: &Tilemap, ts: &Sprite, level: usize) -> Result<HashSet<(usize, usize)>> {
    let layers = level_layers(m, level)?;
    let wall_tiles: HashSet<i32> =
        ts.wall_sets.iter().flat_map(|ws| ws.tiles.iter()).filter(|(k, _)| is_wall_key(k)).map(|(_, &i)| i).collect();
    Ok(interior_of(layers, m.cols, m.rows, &wall_tiles))
}

fn interior_of(layers: &[MapLayer], cols: usize, rows: usize, wall_tiles: &HashSet<i32>) -> HashSet<(usize, usize)> {
    let (c, r) = (cols as i64, rows as i64);
    let (wl, nl) = (layer_named(layers, "west_wall"), layer_named(layers, "north_wall"));
    let at = |li: Option<usize>, x: i64, y: i64| {
        li.is_some_and(|li| 0 <= x && x < c && 0 <= y && y < r && wall_tiles.contains(&layers[li].cells[(y * c + x) as usize]))
    };
    let w = |x, y| at(wl, x, y);
    let n = |x, y| at(nl, x, y);
    let mut todo: Vec<(i64, i64)> = Vec::new();
    for y in 0..r {
        for x in 0..c {
            if x == c - 1 || y == r - 1 || (x == 0 && !w(0, y)) || (y == 0 && !n(x, 0)) {
                todo.push((x, y));
            }
        }
    }
    let mut outside: HashSet<(i64, i64)> = todo.iter().copied().collect();
    while let Some((x, y)) = todo.pop() {
        for (nx, ny, blocked) in [(x + 1, y, w(x + 1, y)), (x - 1, y, w(x, y)), (x, y + 1, n(x, y + 1)), (x, y - 1, n(x, y))] {
            if 0 <= nx && nx < c && 0 <= ny && ny < r && !blocked && outside.insert((nx, ny)) {
                todo.push((nx, ny));
            }
        }
    }
    let mut inside = HashSet::new();
    for y in 0..r {
        for x in 0..c {
            if !outside.contains(&(x, y)) {
                inside.insert((x as usize, y as usize));
            }
        }
    }
    inside
}

/// A level's layers with the walls that stand in front of a room (the cell behind them is
/// inside) swapped for low stubs, Sims/X-COM style, so you can see in. Doesn't change the map.
pub fn cutaway_layers(m: &Tilemap, ts: &Sprite, level: usize) -> Result<Vec<MapLayer>> {
    let mut layers = level_layers(m, level)?.to_vec();
    let inside = interior_cells(m, ts, level)?;
    let (cols, rows) = (m.cols, m.rows);
    for ws in &ts.wall_sets {
        if !ws.tiles.contains_key("west:low:0") {
            continue;
        }
        let key_of = key_of(ws);
        for name in ["west_wall", "north_wall"] {
            let Some(li) = layer_named(&layers, name) else { continue };
            for y in 0..rows {
                for x in 0..cols {
                    // The cell behind a west wall is (x-1, y); behind a north wall, (x, y-1).
                    let behind = if name == "west_wall" { x.checked_sub(1).map(|bx| (bx, y)) } else { y.checked_sub(1).map(|by| (x, by)) };
                    let cell = &mut layers[li].cells[y * cols + x];
                    let Some(k) = key_of.get(cell).filter(|k| is_wall_key(k)) else { continue };
                    if behind.is_some_and(|b| inside.contains(&b)) {
                        let parts: Vec<&str> = k.split(':').collect();
                        let [side, kind, j] = parts[..] else { continue };
                        *cell = tile_of(ws, &format!("{side}:{}:{j}", if kind == "door" { "lowdoor" } else { "low" }))?;
                    }
                }
            }
        }
        retile_wall_layers(&mut layers, cols, rows, ws)?;
    }
    Ok(layers)
}

// TODO(merge): dedupe with autotile::layer_order
fn layer_order(ts: &Sprite) -> Vec<String> {
    let is_roof = |t: &&crate::sprite::Terrain| t.kind == "roof" || t.name.starts_with("roof");
    let names = |roof: Option<bool>| -> Vec<String> {
        ts.terrains.iter().filter(|t| roof.is_none_or(|r| is_roof(t) == r)).map(|t| t.name.clone()).collect()
    };
    let mut order = Vec::new();
    if ts.iso_floor.is_some() {
        order.push("floor".to_string());
        order.extend(names(None));
        order.extend(["shadow", "west_wall", "north_wall", "object", "ceiling"].map(String::from));
    } else {
        order.push("ground".to_string());
        order.extend(names(Some(false)));
        order.push("deco".to_string());
        order.extend(names(Some(true)));
    }
    order
}

// TODO(merge): dedupe with autotile::ensure_layer
fn ensure_layer(m: &mut Tilemap, ts: &Sprite, name: &str, level: usize) -> Result<usize> {
    let (cols, rows) = (m.cols, m.rows);
    let layers = level_layers_mut(m, level)?;
    if let Some(i) = layers.iter().position(|l| l.name == name) {
        return Ok(i);
    }
    let order = layer_order(ts);
    // Ranks doubled so a layer not in the order can sit half a step below its end.
    let rank = |n: &str| order.iter().position(|o| o == n).map_or(2 * order.len() as i64 - 1, |i| 2 * i as i64);
    let at = layers.iter().position(|l| rank(&l.name) > rank(name)).unwrap_or(layers.len());
    layers.insert(at, MapLayer { name: name.into(), cells: vec![-1; cols * rows], visible: true });
    Ok(at)
}

/// Hang slab edges on level-1's 'ceiling' layer under level's floor wherever its +x or +y side
/// is open (no floor next to it), so upper floors show their thickness. Returns edges placed.
pub fn retile_slabs(m: &mut Tilemap, ts: &Sprite, level: usize) -> Result<usize> {
    if level < 1 || level > m.levels.len() {
        return Ok(0);
    }
    let Some(ws) = ts.wall_sets.iter().find(|w| w.tiles.contains_key("slab:es")) else { return Ok(0) };
    let flat: HashSet<&str> = std::iter::once("floor").chain(ts.terrains.iter().map(|t| t.name.as_str())).collect();
    let (cols, rows) = (m.cols, m.rows);
    let floor: Vec<bool> = {
        let above: Vec<&MapLayer> = m.level_layers(level).iter().filter(|l| flat.contains(l.name.as_str())).collect();
        (0..cols * rows).map(|i| above.iter().any(|l| l.cells[i] >= 0)).collect()
    };
    let has = |x: usize, y: usize| x < cols && y < rows && floor[y * cols + x];
    let slabs: HashSet<i32> =
        ts.wall_sets.iter().flat_map(|w| SLAB_KEYS.iter().filter_map(|k| w.tiles.get(*k).copied())).collect();
    let mut ci = layer_named_first(m.level_layers(level - 1), "ceiling");
    let mut n = 0;
    for y in 0..rows {
        for x in 0..cols {
            let mut edges = String::new();
            if has(x, y) && !has(x + 1, y) {
                edges.push('e');
            }
            if has(x, y) && !has(x, y + 1) {
                edges.push('s');
            }
            if !edges.is_empty() && ci.is_none() {
                ci = Some(ensure_layer(m, ts, "ceiling", level - 1)?);
            }
            let Some(ci) = ci else { continue };
            let cell = &mut level_layers_mut(m, level - 1)?[ci].cells[y * cols + x];
            if !edges.is_empty() {
                *cell = tile_of(ws, &format!("slab:{edges}"))?;
                n += 1;
            } else if slabs.contains(cell) {
                *cell = -1;
            }
        }
    }
    Ok(n)
}

fn layer_named_first(layers: &[MapLayer], name: &str) -> Option<usize> {
    layers.iter().position(|l| l.name == name)
}
