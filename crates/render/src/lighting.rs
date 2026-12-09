//! Units, render-time shadows and lights for isometric previews, and baking the shadows into
//! tiles. Ported from tiles.py; every integer operation follows the Python so the pixels match.

use std::collections::{BTreeSet, HashMap, HashSet};

use pixelforge_core::markers::{LIGHT_COLOR, cell_px, light_markers, parse_color};
use pixelforge_core::{Error, MapLayer, Result, Sprite, Tilemap};
use pixelforge_core::tilemap::Orientation;
use serde_json::{Map, Value, json};

use crate::composite;
use crate::map::{IsoGeom, TileCache};
use crate::Image;

/// A character standing in a cell, for previews only (not stored in the map). `pivot` is the
/// pixel of `image` whose top-left corner is the unit's ground point.
#[derive(Clone, Debug)]
pub struct PlacedUnit {
    pub image: Image,
    pub pivot: (i64, i64),
    pub x: usize,
    pub y: usize,
    pub level: usize,
}

/// Night-blue, blended over the floor with this alpha.
pub const SHADOW_RGBA: [u8; 4] = [12, 10, 36, 110];
/// A tile column h px tall casts a shadow h / SHADOW_RATIO px along the light.
pub const SHADOW_RATIO: i64 = 2;
/// Screen strength (of 255) per band, innermost first, at intensity 1.
pub const LIGHT_BANDS: [i64; 3] = [112, 68, 34];

/// An 8-bit mask the size of the map image (Pillow's "L" image).
#[derive(Clone, Debug)]
pub struct Mask {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl Mask {
    pub fn new(width: usize, height: usize) -> Mask {
        Mask { width, height, data: vec![0; width * height] }
    }

    /// `mask.paste(value, pos, solid(img))`: set `value` wherever `img` has any alpha.
    pub fn paste_solid(&mut self, value: u8, (x, y): (i64, i64), img: &Image) {
        for sy in 0..img.height {
            let dy = y + sy as i64;
            if dy < 0 || dy >= self.height as i64 {
                continue;
            }
            for sx in 0..img.width {
                let dx = x + sx as i64;
                if dx >= 0 && dx < self.width as i64 && img.data[(sy * img.width + sx) * 4 + 3] != 0 {
                    self.data[dy as usize * self.width + dx as usize] = value;
                }
            }
        }
    }

    fn get(&self, x: i64, y: i64) -> u8 {
        self.data[y as usize * self.width + x as usize]
    }
}

/// Ground pixels, relative to the tile image's top-left, that the tile shades. The light
/// travels toward +x on the grid, which is down-right on screen along the 2:1 floor line, so
/// every column of the tile casts a run of pixels (k, k // 2) and (k, (k + 1) // 2) from its
/// lowest opaque pixel, k = 1..height // SHADOW_RATIO. Sorted.
pub fn shadow_offsets(img: &Image) -> Vec<(i64, i64)> {
    let mut out = BTreeSet::new();
    for x in 0..img.width {
        let mut ys = (0..img.height).filter(|&y| img.data[(y * img.width + x) * 4 + 3] != 0);
        let Some(first) = ys.next() else { continue };
        let last = ys.next_back().unwrap_or(first) as i64;
        let first = first as i64;
        for k in 1..=(last - first + 1) / SHADOW_RATIO {
            out.insert((x as i64 + k, last + k / 2));
            out.insert((x as i64 + k, last + (k + 1) / 2)); // two rows: no gaps between columns
        }
    }
    out.into_iter().collect()
}

fn floor_div(a: i64, b: i64) -> i64 {
    a.div_euclid(b)
}

/// Screen a light's color onto the opaque pixels within `radius` cells (an ellipse on screen)
/// in three bands, so it reads as pixel-art rings instead of a gradient. Screen never darkens
/// and keeps the hue of the light, so floors warm up instead of going muddy.
#[allow(clippy::too_many_arguments)]
pub fn apply_light(img: &mut Image, cx: f64, cy: f64, fw: usize, fh: usize, radius: f64, color: [u8; 3], intensity: f64) {
    let (fw, fh) = (fw as f64, fh as f64);
    let sqrt2 = 2f64.powf(0.5);
    let (rx, ry) = (radius * fw / 2.0 * sqrt2, radius * fh / 2.0 * sqrt2);
    let amt: Vec<i64> = LIGHT_BANDS.iter().map(|&b| ((b as f64 * intensity + 0.5) as i64).min(255)).collect();
    let gains: Vec<[i64; 3]> = amt.iter().map(|&a| color.map(|c| (c as i64 * a) >> 8)).collect();
    let y0 = ((cy - ry) as i64).max(0);
    let y1 = (((cy + ry) as i64) + 1).min(img.height as i64);
    let x0 = ((cx - rx) as i64).max(0);
    let x1 = (((cx + rx) as i64) + 1).min(img.width as i64);
    let clamp = |v: i64| v.clamp(0, 255) as u8;
    for y in y0..y1 {
        let v = (y as f64 + 0.5 - cy) / (fh / 2.0);
        for x in x0..x1 {
            let u = (x as f64 + 0.5 - cx) / (fw / 2.0);
            let d2 = (u * u + v * v) / 2.0 / (radius * radius); // (distance in cells / radius) squared
            let i = (y as usize * img.width + x as usize) * 4;
            if d2 >= 1.0 || img.data[i + 3] == 0 {
                continue;
            }
            let g = gains[if d2 < 1.0 / 9.0 { 0 } else if d2 < 4.0 / 9.0 { 1 } else { 2 }];
            for (px, gain) in img.data[i..i + 3].iter_mut().zip(g) {
                *px = clamp(255 - floor_div((255 - *px as i64) * (255 - gain), 255));
            }
        }
    }
}

type Shade = HashMap<i32, Vec<(i64, i64)>>;

/// Map-image pixels of the level's floor (`floor` mask) that the caster layers' tiles shadow.
fn shadow_hits(
    m: &Tilemap,
    g: &IsoGeom,
    level: usize,
    casters: &[&MapLayer],
    tiles: &mut TileCache,
    shade: &mut Shade,
    floor: &Mask,
) -> HashSet<(i64, i64)> {
    let mut hit = HashSet::new();
    for l in casters {
        for y in 0..m.rows {
            for x in 0..m.cols {
                let t = l.get(m.cols, x, y);
                let Some(img) = tiles.get(t) else { continue };
                let offs = shade.entry(t).or_insert_with(|| shadow_offsets(img));
                let (bx, by) = g.cell_xy(x, y, level);
                hit.extend(offs.iter().map(|&(dx, dy)| (bx + dx, by + dy)));
            }
        }
    }
    hit.retain(|&(x, y)| x >= 0 && y >= 0 && (x as usize) < floor.width && (y as usize) < floor.height && floor.get(x, y) != 0);
    hit
}

/// Blend [`SHADOW_RGBA`] over the shadowed floor pixels. The pixels are a set, so overlapping
/// shadows don't double up.
#[allow(clippy::too_many_arguments)]
pub(crate) fn cast_shadows(
    m: &Tilemap,
    g: &IsoGeom,
    level: usize,
    casters: &[&MapLayer],
    tiles: &mut TileCache,
    shade: &mut Shade,
    floor: &Mask,
    dst: &mut Image,
) {
    let [r0, g0, b0, a0] = SHADOW_RGBA.map(|v| v as u32);
    for (x, y) in shadow_hits(m, g, level, casters, tiles, shade, floor) {
        let i = (y as usize * dst.width + x as usize) * 4;
        let p = &mut dst.data[i..i + 3];
        for (c, s) in p.iter_mut().zip([r0, g0, b0]) {
            *c = ((*c as u32 * (255 - a0) + s * a0) / 255) as u8;
        }
    }
}

fn as_f64(v: Option<&Value>, default: f64) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(default),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(default),
        Some(Value::Bool(b)) => *b as u8 as f64,
        _ => default,
    }
}

/// Indoor darkening (`dark` is 255 inside rooms), then the level's light markers (props: radius
/// in cells, color, intensity).
pub(crate) fn light_level(m: &Tilemap, ts: &Sprite, level: usize, dst: &mut Image, dark: Option<&Mask>, indoor: f64) {
    if let Some(dark) = dark {
        let k = (256.0 * (1.0 - indoor) + 0.5) as i64;
        let table: Vec<u8> = (0..256i64).map(|c| ((c * k) >> 8).clamp(0, 255) as u8).collect();
        for (i, px) in dst.data.chunks_mut(4).enumerate() {
            if dark.data[i] == 255 {
                for c in &mut px[..3] {
                    *c = table[*c as usize];
                }
            }
        }
    }
    let Some([fw, fh]) = ts.iso_floor else { return };
    for mk in light_markers(m) {
        if mk["level"].as_u64() != Some(level as u64) {
            continue;
        }
        let p = mk["props"].as_object();
        let prop = |k: &str| p.and_then(|p| p.get(k));
        let (cx, cy) = cell_px(
            m,
            ts,
            as_f64(mk.get("x"), 0.0) + as_f64(mk.get("w"), 0.0) / 2.0,
            as_f64(mk.get("y"), 0.0) + as_f64(mk.get("h"), 0.0) / 2.0,
            level,
        );
        apply_light(dst, cx, cy, fw, fh, as_f64(prop("radius"), 4.0), parse_color(prop("color"), LIGHT_COLOR), as_f64(prop("intensity"), 1.0));
    }
}

/// Cells enclosed by walls (doors count as walls): everything not reachable from off-map.
// TODO(merge): dedupe with the cutaway helper's interior_cells.
pub(crate) fn interior_cells(m: &Tilemap, ts: &Sprite, level: usize) -> HashSet<(usize, usize)> {
    let wall_tiles: HashSet<i32> = ts
        .wall_sets
        .iter()
        .flat_map(|ws| ws.tiles.iter())
        .filter(|(k, _)| matches!(k.split(':').next(), Some("west" | "north")))
        .map(|(_, &i)| i)
        .collect();
    let layers = m.level_layers(level);
    let wl = layers.iter().find(|l| l.name == "west_wall");
    let nl = layers.iter().find(|l| l.name == "north_wall");
    let blocked = |l: Option<&MapLayer>, x: i64, y: i64| {
        l.is_some_and(|l| x >= 0 && y >= 0 && (x as usize) < m.cols && (y as usize) < m.rows && wall_tiles.contains(&l.get(m.cols, x as usize, y as usize)))
    };
    let (w, n) = (|x, y| blocked(wl, x, y), |x, y| blocked(nl, x, y));
    let mut todo: Vec<(i64, i64)> = (0..m.rows as i64)
        .flat_map(|y| (0..m.cols as i64).map(move |x| (x, y)))
        .filter(|&(x, y)| x == m.cols as i64 - 1 || y == m.rows as i64 - 1 || (x == 0 && !w(0, y)) || (y == 0 && !n(x, 0)))
        .collect();
    let mut outside: HashSet<(i64, i64)> = todo.iter().copied().collect();
    while let Some((x, y)) = todo.pop() {
        for (nx, ny, blk) in [(x + 1, y, w(x + 1, y)), (x - 1, y, w(x, y)), (x, y + 1, n(x, y + 1)), (x, y - 1, n(x, y))] {
            if nx >= 0 && ny >= 0 && nx < m.cols as i64 && ny < m.rows as i64 && !blk && outside.insert((nx, ny)) {
                todo.push((nx, ny));
            }
        }
    }
    (0..m.rows).flat_map(|y| (0..m.cols).map(move |x| (x, y))).filter(|&(x, y)| !outside.contains(&(x as i64, y as i64))).collect()
}

/// Even-odd point-in-polygon test (iso.py's `_inside`).
fn inside(poly: &[(f64, f64)], px: f64, py: f64) -> bool {
    let mut inside = false;
    for i in 0..poly.len() {
        let ((x1, y1), (x2, y2)) = (poly[i], poly[(i + 1) % poly.len()]);
        if (y1 > py) != (y2 > py) {
            let xc = x1 + (py - y1) * (x2 - x1) / (y2 - y1);
            if px < xc {
                inside = !inside;
            }
        }
    }
    inside
}

/// Pixels of a tile image whose centers lie in the floor diamond (iso.py's `diamond_mask`),
/// sorted.
// TODO(merge): dedupe with the iso module's diamond_mask.
pub fn diamond_mask(tile_w: usize, tile_h: usize, img_h: usize) -> Vec<(i64, i64)> {
    let units = (tile_w / 4) as i64;
    let (x, y) = ((tile_w / 2) as i64, (img_h - tile_h) as i64);
    let poly: Vec<(f64, f64)> = [(x, y), (x + 2 * units, y + units), (x, y + 2 * units), (x - 2 * units, y + units)]
        .iter()
        .map(|&(a, b)| (a as f64, b as f64))
        .collect();
    let (min_x, max_x) = (poly.iter().map(|p| p.0 as i64).min().unwrap_or(0), poly.iter().map(|p| p.0 as i64).max().unwrap_or(0));
    let (min_y, max_y) = (poly.iter().map(|p| p.1 as i64).min().unwrap_or(0), poly.iter().map(|p| p.1 as i64).max().unwrap_or(0));
    let mut out = Vec::new();
    for px in min_x..max_x {
        for py in min_y..max_y {
            if inside(&poly, px as f64 + 0.5, py as f64 + 0.5) {
                out.push((px, py));
            }
        }
    }
    out
}

fn is_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn layers_mut(m: &mut Tilemap, level: usize) -> &mut Vec<MapLayer> {
    if level == 0 { &mut m.layers } else { &mut m.levels[level - 1] }
}

/// Index of the named layer on a level, creating it at its place in the automatic layer order
/// (isometric: floor, terrains, shadow, walls, objects, ceiling) if missing.
// TODO(merge): dedupe with the tiles module's ensure_layer.
fn ensure_layer(m: &mut Tilemap, ts: &Sprite, name: &str, level: usize) -> usize {
    let (cols, rows) = (m.cols, m.rows);
    let order: Vec<&str> = ["floor"]
        .into_iter()
        .chain(ts.terrains.iter().map(|t| t.name.as_str()))
        .chain(["shadow", "west_wall", "north_wall", "object", "ceiling"])
        .collect();
    let rank = |n: &str| order.iter().position(|&o| o == n).map_or(order.len() as f64 - 0.5, |i| i as f64);
    let layers = layers_mut(m, level);
    if let Some(i) = layers.iter().position(|l| l.name == name) {
        return i;
    }
    let at = layers.iter().position(|l| rank(&l.name) > rank(name)).unwrap_or(layers.len());
    layers.insert(at, MapLayer { name: name.to_string(), cells: vec![-1; cols * rows], visible: true });
    at
}

/// Palette index (1-based) of the shadow color, appending it if missing (`Sprite.color_index`).
fn shadow_ink(ts: &mut Sprite) -> Result<u8> {
    if let Some(i) = ts.palette.iter().position(|&c| c == SHADOW_RGBA) {
        return Ok(i as u8 + 1);
    }
    if ts.palette.len() >= pixelforge_core::color::MAX_COLORS {
        return Err(Error::Invalid("Palette is full".into()));
    }
    ts.palette.push(SHADOW_RGBA);
    Ok(ts.palette.len() as u8)
}

type Shape = Vec<(i64, i64)>;

fn tile_props_mut(ts: &mut Sprite) -> &mut Map<String, Value> {
    let v = ts.extra.entry("tile_props").or_insert_with(|| json!({}));
    if !v.is_object() {
        *v = json!({});
    }
    v.as_object_mut().expect("just made an object")
}

fn clear_tile(ts: &mut Sprite, t: usize) {
    let (Some((tw, th, _, _)), Some((ox, oy))) = (ts.tile_grid(), ts.tile_origin(t)) else { return };
    let w = ts.width;
    let cel = &mut ts.cels[0][0].pixels;
    for y in 0..th {
        cel[(oy + y) * w + ox..(oy + y) * w + ox + tw].fill(0);
    }
}

/// Bake the render-time shadows into tiles: for every cell of the level (all levels if `None`)
/// whose floor is shaded, a semi-transparent tile holding exactly that cell's shadow shape,
/// placed on the level's "shadow" layer (drawn above the floor layers, below walls). Identical
/// shapes share a tile. Shadow tiles are tagged `tile_props` `{"shadow": true}` and `tile_kinds`
/// "shadow"; a re-bake reuses identical ones and recycles shadow tiles that no layer of this map
/// and none of `keep` (tiles other maps on the tileset use) references, so the tileset doesn't
/// grow with every edit. Returns (shadow tiles in use, cells shaded).
///
/// Shapes with the same first pixel are ordered by their pixels (Python's order is arbitrary).
pub fn bake_shadows(m: &mut Tilemap, ts: &mut Sprite, level: Option<usize>, keep: &HashSet<i32>) -> Result<(usize, usize)> {
    if m.orientation != Orientation::Isometric {
        return Err(Error::Invalid("Shadows are only baked for isometric maps".into()));
    }
    let g = IsoGeom::new(m, ts).ok_or_else(|| Error::Invalid(format!("{} is not an isometric tileset", ts.name)))?;
    let (tw, th, fw, fh) = (g.tile_w, g.tile_h, g.floor_w, g.floor_h);
    let levels: Vec<usize> = match level {
        None => (0..m.level_count()).collect(),
        Some(l) => vec![l],
    };
    for &lv in &levels {
        if lv >= m.level_count() {
            return Err(Error::Invalid(format!("No level {lv}; map has levels 0..{}", m.level_count() - 1)));
        }
        for l in layers_mut(m, lv).iter_mut().filter(|l| l.name == "shadow") {
            l.cells.fill(-1);
        }
    }
    let mut tiles = TileCache::new(ts, composite(ts, 0, None));
    let diamond = diamond_mask(fw, fh, th);
    let flat: HashSet<&str> = ["floor"].into_iter().chain(ts.terrains.iter().map(|t| t.name.as_str())).collect();
    let mut shade = Shade::new();
    let mut shapes: Vec<HashMap<(usize, usize), Shape>> = vec![HashMap::new(); m.level_count()];
    for &lv in &levels {
        let layers: Vec<&MapLayer> = m.level_layers(lv).iter().filter(|l| l.visible).collect();
        let mut floor = Mask::new(g.size.0, g.size.1);
        for l in layers.iter().filter(|l| flat.contains(l.name.as_str())) {
            for y in 0..m.rows {
                for x in 0..m.cols {
                    if let Some(img) = tiles.get(l.get(m.cols, x, y)) {
                        floor.paste_solid(255, g.cell_xy(x, y, lv), img);
                    }
                }
            }
        }
        let casters: Vec<&MapLayer> =
            layers.iter().copied().filter(|l| !flat.contains(l.name.as_str()) && l.name != "shadow" && l.name != "ceiling").collect();
        let hit = shadow_hits(m, &g, lv, &casters, &mut tiles, &mut shade, &floor);
        for y in 0..m.rows {
            for x in 0..m.cols {
                let (bx, by) = g.cell_xy(x, y, lv);
                let shape: Shape = diamond.iter().copied().filter(|&(dx, dy)| hit.contains(&(bx + dx, by + dy))).collect();
                if !shape.is_empty() {
                    shapes[lv].insert((x, y), shape);
                }
            }
        }
    }
    drop(tiles);

    let pool: Vec<i32> = ts
        .extra
        .get("tile_props")
        .and_then(Value::as_object)
        .map(|o| o.iter().filter(|(_, p)| p.get("shadow").is_some_and(is_truthy)).filter_map(|(i, _)| i.parse().ok()).collect())
        .unwrap_or_default();
    let used: HashSet<i32> = (0..m.level_count()).flat_map(|lv| m.level_layers(lv).iter().flat_map(|l| l.cells.iter().copied())).collect();
    let kept: HashSet<i32> = pool.iter().copied().filter(|t| used.contains(t) || keep.contains(t)).collect();
    let wanted: Vec<Shape> = {
        let set: BTreeSet<&Shape> = levels.iter().flat_map(|&lv| shapes[lv].values()).collect();
        let mut v: Vec<Shape> = set.into_iter().cloned().collect();
        v.sort_by(|a, b| a[0].cmp(&b[0]).then_with(|| a.cmp(b)));
        v
    };
    let ink = shadow_ink(ts)?;

    let picture = |ts: &Sprite, t: i32| -> Shape {
        let ((tw, th), Some((ox, oy))) = ((tw, th), ts.tile_origin(t as usize)) else { return Vec::new() };
        let cel = &ts.cels[0][0].pixels;
        let mut v: Shape = Vec::new();
        for y in 0..th {
            for x in 0..tw {
                if cel[(oy + y) * ts.width + ox + x] != 0 {
                    v.push((x as i64, y as i64));
                }
            }
        }
        v.sort();
        v
    };
    let mut have: HashMap<Shape, i32> = HashMap::new();
    let mut desc = pool.clone();
    desc.sort_unstable_by(|a, b| b.cmp(a));
    for &t in &desc {
        have.insert(picture(ts, t), t);
    }
    let mut assign: HashMap<Shape, i32> = wanted.iter().filter_map(|sh| have.get(sh).map(|&t| (sh.clone(), t))).collect();
    let mut free: Vec<i32> = {
        let assigned: HashSet<i32> = assign.values().copied().collect();
        pool.iter().copied().filter(|t| !kept.contains(t) && !assigned.contains(t)).collect()
    };
    let missing: Vec<&Shape> = wanted.iter().filter(|sh| !assign.contains_key(*sh)).collect();
    for sh in missing {
        if free.is_empty() {
            let n = ts.tile_count();
            if ts.height + th > 4096 {
                return Err(Error::Invalid("Width and height must be between 1 and 4096".into()));
            }
            let extra = ts.width * th;
            for layer in &mut ts.cels {
                for cel in layer {
                    cel.pixels.resize(cel.pixels.len() + extra, 0);
                }
            }
            ts.height += th;
            free = (n as i32..ts.tile_count() as i32).collect();
            for &t in &free {
                tile_props_mut(ts).insert(t.to_string(), json!({"shadow": true}));
                ts.tile_kinds.insert(t.to_string(), "shadow".into());
            }
        }
        let t = free.remove(0);
        clear_tile(ts, t as usize);
        if let Some((ox, oy)) = ts.tile_origin(t as usize) {
            let w = ts.width;
            for &(x, y) in sh {
                ts.cels[0][0].pixels[(oy + y as usize) * w + ox + x as usize] = ink;
            }
        }
        assign.insert(sh.clone(), t);
    }
    for &t in &free {
        clear_tile(ts, t as usize); // recycled but not needed any more
    }
    for &lv in &levels {
        if shapes[lv].is_empty() {
            continue;
        }
        let at = ensure_layer(m, ts, "shadow", lv);
        let cols = m.cols;
        let cells = &mut layers_mut(m, lv)[at].cells;
        for (&(x, y), sh) in &shapes[lv] {
            cells[y * cols + x] = assign[sh];
        }
    }
    let distinct: HashSet<i32> = assign.values().copied().collect();
    Ok((distinct.len(), levels.iter().map(|&lv| shapes[lv].len()).sum()))
}
