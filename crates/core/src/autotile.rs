//! Autotiling (47-tile blob from 5 source tiles), top-down roof tiles, and the map-side helpers
//! that pick tiles for terrain cells. Ported from `tiles.py`.

use std::collections::{BTreeSet, HashSet};
use std::sync::LazyLock;

use crate::sprite::{Sprite, Terrain};
use crate::tilemap::{MapLayer, Tilemap};
use crate::{Error, Result};

/// Neighbor names in Tiled's wangid order; bit `i` of a mask is `DIRS[i]`.
pub const DIRS: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
/// Direction indexes into [`DIRS`].
pub const N: usize = 0;
pub const NE: usize = 1;
pub const E: usize = 2;
pub const SE: usize = 3;
pub const S: usize = 4;
pub const SW: usize = 5;
pub const W: usize = 6;
pub const NW: usize = 7;
/// (dx, dy) of each neighbor, indexed like [`DIRS`].
pub const OFFSET: [(i32, i32); 8] = [
    (0, -1),
    (1, -1),
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
];

/// Mask bit of a direction index.
pub const fn bit(dir: usize) -> u8 {
    1 << dir
}

/// Corner → its two adjacent edges.
pub const CORNERS: [(usize, usize, usize); 4] = [(NE, N, E), (SE, S, E), (SW, S, W), (NW, N, W)];

/// Source tile roles, in the order the 5 source indices are given.
pub const ISLAND: usize = 0;
pub const HSTRIP: usize = 1;
pub const VSTRIP: usize = 2;
pub const CROSS: usize = 3;
pub const FILL: usize = 4;
pub const SOURCE_ROLES: [&str; 5] = [
    "island",
    "horizontal strip",
    "vertical strip",
    "cross",
    "fill",
];

/// A quarter of a tile (or, for iso, a sub-diamond of the floor).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quadrant {
    TL,
    TR,
    BL,
    BR,
}

/// (quadrant, vertical neighbor, horizontal neighbor, diagonal neighbor, (qx, qy)).
pub type QuadrantInfo = (Quadrant, usize, usize, usize, (usize, usize));

/// Quadrant → (vertical neighbor, horizontal neighbor, diagonal neighbor, (qx, qy)).
pub const QUADRANTS: [QuadrantInfo; 4] = [
    (Quadrant::TL, N, W, NW, (0, 0)),
    (Quadrant::TR, N, E, NE, (1, 0)),
    (Quadrant::BL, S, W, SW, (0, 1)),
    (Quadrant::BR, S, E, SE, (1, 1)),
];

fn quadrant_info(q: Quadrant) -> (usize, usize, usize, (usize, usize)) {
    let (_, v, h, d, xy) = QUADRANTS
        .iter()
        .find(|e| e.0 == q)
        .expect("all quadrants listed");
    (*v, *h, *d, *xy)
}

/// Drop corner bits whose two adjacent edges aren't both connected (they can't be seen).
pub fn reduce_mask(mut mask: u8) -> u8 {
    for (corner, a, b) in CORNERS {
        if !(mask & bit(a) != 0 && mask & bit(b) != 0) {
            mask &= !bit(corner);
        }
    }
    mask
}

static BLOB: LazyLock<Vec<u8>> = LazyLock::new(|| {
    (0..=255u8)
        .map(reduce_mask)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
});

/// The 47 distinct reduced masks, ascending.
pub fn blob_masks() -> &'static [u8] {
    &BLOB
}

/// Which source tile a quadrant of a tile with neighbor `mask` is cut from.
pub fn quadrant_role(mask: u8, quadrant: Quadrant) -> usize {
    let (v, h, d, _) = quadrant_info(quadrant);
    let (vert, horiz, diag) = (mask & bit(v) != 0, mask & bit(h) != 0, mask & bit(d) != 0);
    match (vert, horiz) {
        (false, false) => ISLAND,
        (true, false) => VSTRIP,
        (false, true) => HSTRIP,
        (true, true) => {
            if diag {
                FILL
            } else {
                CROSS
            }
        }
    }
}

// --- private copies of sprite/iso helpers ---------------------------------------------------

/// Grow or crop the canvas, anchored top-left.
// TODO(merge): dedupe with Sprite::resize if another helper adds one.
fn resize(s: &mut Sprite, width: usize, height: usize) -> Result<()> {
    if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) {
        return Err(Error::Invalid(
            "Width and height must be between 1 and 4096".into(),
        ));
    }
    let (ow, oh) = (s.width, s.height);
    for layer in &mut s.cels {
        for cel in layer {
            let mut out = vec![0u8; width * height];
            for y in 0..height.min(oh) {
                for x in 0..width.min(ow) {
                    out[y * width + x] = cel.pixels[y * ow + x];
                }
            }
            cel.pixels = out;
        }
    }
    s.width = width;
    s.height = height;
    Ok(())
}

type Point = (i32, i32);

fn inside(poly: &[Point], px: f64, py: f64) -> bool {
    let mut inside = false;
    let n = poly.len();
    for i in 0..n {
        let ((x1, y1), (x2, y2)) = (poly[i], poly[(i + 1) % n]);
        let (y1f, y2f) = (y1 as f64, y2 as f64);
        if (y1f > py) != (y2f > py) {
            let xc = x1 as f64 + (py - y1f) * (x2 - x1) as f64 / (y2f - y1f);
            if px < xc {
                inside = !inside;
            }
        }
    }
    inside
}

/// Pixels whose centers lie inside the polygon.
// TODO(merge): dedupe with iso::raster
fn raster(poly: &[Point]) -> Vec<Point> {
    let (x0, x1) = (
        poly.iter().map(|p| p.0).min().unwrap_or(0),
        poly.iter().map(|p| p.0).max().unwrap_or(0),
    );
    let (y0, y1) = (
        poly.iter().map(|p| p.1).min().unwrap_or(0),
        poly.iter().map(|p| p.1).max().unwrap_or(0),
    );
    let mut out = Vec::new();
    for y in y0..y1 {
        for x in x0..x1 {
            if inside(poly, x as f64 + 0.5, y as f64 + 0.5) {
                out.push((x, y));
            }
        }
    }
    out
}

/// Pixels of the floor diamond of a tile whose image is `img_h` tall.
// TODO(merge): dedupe with iso::diamond_mask
fn diamond_mask(tile_w: usize, tile_h: usize, img_h: usize) -> Vec<Point> {
    let units = (tile_w / 4) as i32;
    let (x, y) = ((tile_w / 2) as i32, img_h as i32 - tile_h as i32);
    let poly = [
        (x, y),
        (x + 2 * units, y + units),
        (x, y + 2 * units),
        (x - 2 * units, y + units),
    ];
    raster(&poly)
}

/// Which grid-corner sub-diamond a floor pixel belongs to.
// TODO(merge): dedupe with iso::quadrant_of
fn quadrant_of(x: i32, y: i32, tile_w: usize, tile_h: usize, img_h: usize) -> Quadrant {
    let (tw, th, ih) = (tile_w as f64, tile_h as f64, img_h as f64);
    let (cx, cy) = (tw / 2.0, ih - th / 2.0);
    let (dx, dy) = (
        (x as f64 + 0.5 - cx) / (tw / 2.0),
        (y as f64 + 0.5 - cy) / (th / 2.0),
    );
    let (gx, gy) = (dx + dy, dy - dx);
    if gx < 0.0 && gy < 0.0 {
        Quadrant::TL
    } else if gx >= 0.0 && gy < 0.0 {
        Quadrant::TR
    } else if gx < 0.0 {
        Quadrant::BL
    } else {
        Quadrant::BR
    }
}

fn grid(s: &Sprite) -> Result<(usize, usize, usize, usize)> {
    s.tile_grid().ok_or_else(|| {
        Error::Invalid(format!(
            "{} is not a tileset; set a tile size first",
            s.name
        ))
    })
}

fn origin(s: &Sprite, index: i32) -> Result<(usize, usize)> {
    usize::try_from(index)
        .ok()
        .and_then(|i| s.tile_origin(i))
        .ok_or_else(|| {
            Error::Invalid(format!(
                "Tile {index} out of range (tileset has {} tiles)",
                s.tile_count()
            ))
        })
}

// --- autotile ---------------------------------------------------------------------------------

/// Build the 47 blob tiles of a terrain from its 5 source tiles, on every layer and frame.
///
/// Regenerating an existing terrain rewrites its tiles in place; a new terrain gets new rows
/// appended to the bottom of the tileset. Returns the terrain's index in `s.terrains`.
pub fn generate_autotile(
    s: &mut Sprite,
    name: &str,
    source: &[i32],
    kind: Option<&str>,
) -> Result<usize> {
    let (tw, th, cols, rows) = grid(s)?;
    if tw % 2 != 0 || th % 2 != 0 {
        return Err(Error::Invalid(
            "Autotiling needs an even tile size (tiles are assembled from quarters)".into(),
        ));
    }
    if source.len() != 5 {
        return Err(Error::Invalid(format!(
            "source needs 5 tile indices: {}",
            SOURCE_ROLES.join(", ")
        )));
    }
    for &i in source {
        origin(s, i)?;
    }
    let masks = blob_masks();
    let at = match s.terrains.iter().position(|t| t.name == name) {
        Some(i) => i,
        None => {
            let start = (cols * rows) as i32;
            resize(s, s.width, s.height + masks.len().div_ceil(cols) * th)?;
            let tiles = masks
                .iter()
                .enumerate()
                .map(|(i, m)| (m.to_string(), start + i as i32))
                .collect();
            s.terrains.push(Terrain {
                name: name.to_string(),
                source: source.to_vec(),
                tiles,
                kind: String::new(),
            });
            s.terrains.len() - 1
        }
    };
    s.terrains[at].source = source.to_vec();
    if let Some(k) = kind {
        s.terrains[at].kind = k.to_string();
    }
    let terrain = s.terrains[at].clone();
    if s.iso_floor.is_some() {
        generate_iso(s, &terrain, source)?;
        return Ok(at);
    }
    let (hw, hh) = (tw / 2, th / 2);
    let w = s.width;
    let src_origins = source
        .iter()
        .map(|&i| origin(s, i))
        .collect::<Result<Vec<_>>>()?;
    let dst_origins = masks
        .iter()
        .map(|m| {
            let idx = *terrain
                .tiles
                .get(&m.to_string())
                .ok_or_else(|| Error::Invalid(format!("terrain {name} lacks tile {m}")))?;
            origin(s, idx)
        })
        .collect::<Result<Vec<_>>>()?;
    for layer in &mut s.cels {
        for cel in layer {
            // Read sources first so regenerating can't read half-written tiles.
            let src: Vec<Vec<u8>> = src_origins
                .iter()
                .map(|&(ox, oy)| {
                    (0..th)
                        .flat_map(|y| {
                            cel.pixels[(oy + y) * w + ox..(oy + y) * w + ox + tw].to_vec()
                        })
                        .collect()
                })
                .collect();
            for (&m, &(ox, oy)) in masks.iter().zip(&dst_origins) {
                for (q, _, _, _, (qx, qy)) in QUADRANTS {
                    let tile = &src[quadrant_role(m, q)];
                    for y in qy * hh..qy * hh + hh {
                        for x in qx * hw..qx * hw + hw {
                            cel.pixels[(oy + y) * w + ox + x] = tile[y * tw + x];
                        }
                    }
                }
            }
        }
    }
    Ok(at)
}

fn generate_iso(s: &mut Sprite, terrain: &Terrain, source: &[i32]) -> Result<()> {
    let (tw, th, _, _) = grid(s)?;
    let [fw, fh] = s
        .iso_floor
        .ok_or_else(|| Error::Invalid("not an isometric tileset".into()))?;
    let pixels: Vec<(i32, i32, Quadrant)> = diamond_mask(fw, fh, th)
        .into_iter()
        .map(|(x, y)| (x, y, quadrant_of(x, y, fw, fh, th)))
        .collect();
    let masks = blob_masks();
    let w = s.width;
    let src_origins = source
        .iter()
        .map(|&i| origin(s, i))
        .collect::<Result<Vec<_>>>()?;
    let dst_origins = masks
        .iter()
        .map(|m| {
            let idx = *terrain.tiles.get(&m.to_string()).ok_or_else(|| {
                Error::Invalid(format!("terrain {} lacks tile {m}", terrain.name))
            })?;
            origin(s, idx)
        })
        .collect::<Result<Vec<_>>>()?;
    for layer in &mut s.cels {
        for cel in layer {
            let src: Vec<Vec<u8>> = src_origins
                .iter()
                .map(|&(ox, oy)| {
                    (0..th)
                        .flat_map(|y| {
                            cel.pixels[(oy + y) * w + ox..(oy + y) * w + ox + tw].to_vec()
                        })
                        .collect()
                })
                .collect();
            for (&m, &(ox, oy)) in masks.iter().zip(&dst_origins) {
                for y in 0..th {
                    // clear, then copy each floor pixel from its quadrant's source
                    cel.pixels[(oy + y) * w + ox..(oy + y) * w + ox + tw].fill(0);
                }
                for &(x, y, q) in &pixels {
                    let (x, y) = (x as usize, y as usize);
                    cel.pixels[(oy + y) * w + ox + x] = src[quadrant_role(m, q)][y * tw + x];
                }
            }
        }
    }
    for i in source.iter().chain(terrain.tiles.values()) {
        s.tile_kinds.insert(i.to_string(), "floor".into());
    }
    Ok(())
}

// --- roofs ------------------------------------------------------------------------------------

/// Roof surface styles.
pub const ROOF_STYLES: [&str; 3] = ["shingles", "thatch", "slate"];

/// Which sides of each source tile are open roof edges (the cross notches its four inner corners).
const ROOF_OPEN: [&str; 5] = ["NSWE", "NS", "WE", "", ""];

/// Texture of the roof surface at tile pixel (x, y): 'm'id, 't'op (lit) or 'd'ark. Periodic in the
/// tile so neighbors continue it; shingle rows are th/4 tall, staggered by half a width.
fn roof_body(style: &str, x: usize, y: usize, tw: usize, th: usize) -> char {
    let (rh, sw) = ((th / 4).max(2), (tw / 2).max(2));
    let (r, ry) = (y / rh, y % rh);
    let off = (sw / 2) * (r % 2);
    if style == "thatch" {
        // strands running down the slope
        let h = ((((x % tw) * 5 + (y % th) / 2 * 3) as u64 * 2_654_435_761) >> 9) % 8;
        return match h {
            0 => 'd',
            1 => 't',
            _ => 'm',
        };
    }
    let joint = (x + off).is_multiple_of(sw);
    if ry == rh - 1 {
        return 'd'; // the lower edge of each course shades the one below
    }
    if ry == 0 {
        // lit top row; slate joints run through it, shingles overlap the course above
        return if joint && style == "slate" { 'd' } else { 't' };
    }
    if joint { 'd' } else { 'm' }
}

/// Draw the 5 autotile source tiles of a top-down roof (island, horizontal strip, vertical strip,
/// cross, fill) with a shingled/thatched/slate surface, a lit ridge on the top and left edges, a
/// dark eave and 1px outline on open sides, and optionally a drop shadow row below the bottom
/// eave. Then `generate_autotile(.., Some("roof"))` turns them into a roof terrain.
#[allow(clippy::too_many_arguments)]
pub fn generate_roof_tiles(
    s: &mut Sprite,
    tiles: &[i32],
    top: u8,
    mid: u8,
    dark: u8,
    outline: u8,
    style: &str,
    shadow: Option<u8>,
) -> Result<()> {
    if !ROOF_STYLES.contains(&style) {
        return Err(Error::Invalid(format!(
            "style must be one of {}",
            ROOF_STYLES.join(", ")
        )));
    }
    if tiles.len() != 5 {
        return Err(Error::Invalid(format!(
            "tiles needs 5 tile indices: {}",
            SOURCE_ROLES.join(", ")
        )));
    }
    if s.iso_floor.is_some() {
        return Err(Error::Invalid(
            "Roof tiles are for top-down tilesets; iso roofs use build_roof".into(),
        ));
    }
    let (tw, th, _, _) = grid(s)?;
    if tw < 8 || th < 8 {
        return Err(Error::Invalid("Roof tiles need tiles at least 8x8".into()));
    }
    let pick = |c: char| match c {
        't' => top,
        'm' => mid,
        'd' => dark,
        'o' => outline,
        _ => shadow.unwrap_or(0),
    };
    let sh = usize::from(shadow.is_some());
    let (bottom, eave) = (th - 1 - sh, (th / 8).max(2));
    let w = s.width;
    let origins = tiles
        .iter()
        .map(|&i| origin(s, i))
        .collect::<Result<Vec<_>>>()?;
    let cel = s
        .cels
        .first_mut()
        .and_then(|l| l.first_mut())
        .ok_or_else(|| Error::Invalid("sprite has no cels".into()))?;
    for (role, &(ox, oy)) in origins.iter().enumerate() {
        let open = ROOF_OPEN[role];
        let has = |d: char| open.contains(d);
        for y in 0..th {
            for x in 0..tw {
                let mut c = roof_body(style, x, y, tw, th);
                if has('N') && y < 2 {
                    c = ['o', 't'][y];
                }
                if has('W') && x == 1 && c == 'm' {
                    c = 't';
                }
                if has('E') && x == tw - 2 {
                    c = 'd';
                }
                // y > bottom - 1 - eave, in signed arithmetic
                if has('S') && y as i64 > bottom as i64 - 1 - eave as i64 {
                    c = if y > bottom {
                        's'
                    } else if y == bottom {
                        'o'
                    } else {
                        'd'
                    };
                }
                if has('W') && x == 0 && c != 's' {
                    c = 'o';
                }
                if has('E') && x == tw - 1 && c != 's' {
                    c = 'o';
                }
                if role == CROSS && (x == 0 || x == tw - 1) && (y == 0 || y >= bottom) {
                    c = 'o'; // close the outline at the concave corners
                }
                cel.pixels[(oy + y) * w + ox + x] = pick(c);
            }
        }
    }
    Ok(())
}

// --- map-side helpers -------------------------------------------------------------------------

/// Every tile index that belongs to some terrain (blob tiles and sources).
pub fn terrain_members(ts: &Sprite) -> HashSet<i32> {
    ts.terrains
        .iter()
        .flat_map(|t| t.tiles.values().chain(t.source.iter()).copied())
        .collect()
}

/// Isometric layer kinds.
pub const ISO_KINDS: [&str; 6] = [
    "floor",
    "shadow",
    "west_wall",
    "north_wall",
    "object",
    "ceiling",
];

/// Which layer a tile belongs on. Top-down: "ground" for fully opaque tiles, "deco" for tiles with
/// transparency. Isometric: the tile's set kind, else "floor" if it stays inside the floor
/// diamond, "object" if it rises above it. "empty" if the tile is blank.
pub fn tile_kind(ts: &Sprite, index: i32) -> Result<String> {
    if let Some(k) = ts.tile_kinds.get(&index.to_string()) {
        return Ok(k.clone());
    }
    let (tw, th, _, _) = grid(ts)?;
    let (ox, oy) = origin(ts, index)?;
    let mut opaque = Vec::new();
    for y in oy..oy + th {
        for x in ox..ox + tw {
            let any = ts
                .layers
                .iter()
                .enumerate()
                .any(|(li, l)| l.visible && ts.cels[li][0].pixels[y * ts.width + x] != 0);
            if any {
                opaque.push(((x - ox) as i32, (y - oy) as i32));
            }
        }
    }
    if opaque.is_empty() {
        return Ok("empty".into());
    }
    if let Some([fw, fh]) = ts.iso_floor {
        let mask: HashSet<Point> = diamond_mask(fw, fh, th).into_iter().collect();
        return Ok(if opaque.iter().all(|p| mask.contains(p)) {
            "floor"
        } else {
            "object"
        }
        .into());
    }
    Ok(if opaque.len() == tw * th {
        "ground"
    } else {
        "deco"
    }
    .into())
}

/// A roof terrain is one with kind "roof" or a name starting with "roof".
pub fn is_roof(t: &Terrain) -> bool {
    t.kind == "roof" || t.name.starts_with("roof")
}

/// Names of the top-down layers that hold roofs (one per roof terrain).
pub fn roof_layers(ts: &Sprite) -> HashSet<String> {
    if ts.iso_floor.is_some() {
        return HashSet::new();
    }
    ts.terrains
        .iter()
        .filter(|t| is_roof(t))
        .map(|t| t.name.clone())
        .collect()
}

/// Automatic layer stack, bottom to top. Top-down: ground, one layer per terrain, decorations,
/// then roof terrains over everything. Isometric: floor, terrains, then walls and objects (drawn
/// back to front). Baked shadows sit right above the floor layers.
pub fn layer_order(ts: &Sprite) -> Vec<String> {
    let mut out = Vec::new();
    if ts.iso_floor.is_some() {
        out.push("floor".to_string());
        out.extend(ts.terrains.iter().map(|t| t.name.clone()));
        out.extend(["shadow", "west_wall", "north_wall", "object", "ceiling"].map(String::from));
    } else {
        out.push("ground".to_string());
        out.extend(
            ts.terrains
                .iter()
                .filter(|t| !is_roof(t))
                .map(|t| t.name.clone()),
        );
        out.push("deco".to_string());
        out.extend(
            ts.terrains
                .iter()
                .filter(|t| is_roof(t))
                .map(|t| t.name.clone()),
        );
    }
    out
}

fn layers_mut(m: &mut Tilemap, level: usize) -> Result<&mut Vec<MapLayer>> {
    if level == 0 {
        Ok(&mut m.layers)
    } else {
        m.levels
            .get_mut(level - 1)
            .ok_or_else(|| Error::Invalid(format!("map has no level {level}")))
    }
}

/// Index of the named layer on a level, creating it at its place in [`layer_order`] if missing.
pub fn ensure_layer(m: &mut Tilemap, ts: &Sprite, name: &str, level: usize) -> Result<usize> {
    let (cols, rows) = (m.cols, m.rows);
    let layers = layers_mut(m, level)?;
    if let Some(i) = layers.iter().position(|l| l.name == name) {
        return Ok(i);
    }
    let order = layer_order(ts);
    // Doubled ranks so the unknown-name rank (len - 0.5) stays an integer.
    let rank = |n: &str| {
        order
            .iter()
            .position(|o| o == n)
            .map_or(order.len() * 2 - 1, |p| p * 2)
    };
    let mine = rank(name);
    let at = layers
        .iter()
        .position(|l| rank(&l.name) > mine)
        .unwrap_or(layers.len());
    layers.insert(
        at,
        MapLayer {
            name: name.to_string(),
            cells: vec![-1; cols * rows],
            visible: true,
        },
    );
    Ok(at)
}

/// Pick the right blob tile for every cell of `terrain` on a layer. Returns cells updated.
pub fn retile(
    m: &mut Tilemap,
    layer: usize,
    terrain: &Terrain,
    border_connects: bool,
    level: usize,
) -> Result<usize> {
    let members: HashSet<i32> = terrain
        .tiles
        .values()
        .chain(terrain.source.iter())
        .copied()
        .collect();
    let (cols, rows) = (m.cols, m.rows);
    let cells = &mut layers_mut(m, level)?
        .get_mut(layer)
        .ok_or_else(|| Error::Invalid(format!("map has no layer {layer}")))?
        .cells;
    let targets: Vec<(usize, usize)> = (0..rows)
        .flat_map(|y| (0..cols).map(move |x| (x, y)))
        .filter(|&(x, y)| members.contains(&cells[y * cols + x]))
        .collect();
    for &(x, y) in &targets {
        let mut mask = 0u8;
        for (d, (dx, dy)) in OFFSET.iter().enumerate() {
            let (nx, ny) = (x as i64 + *dx as i64, y as i64 + *dy as i64);
            let member = if nx < 0 || ny < 0 || nx >= cols as i64 || ny >= rows as i64 {
                border_connects
            } else {
                members.contains(&cells[ny as usize * cols + nx as usize])
            };
            if member {
                mask |= bit(d);
            }
        }
        let key = reduce_mask(mask).to_string();
        cells[y * cols + x] = *terrain
            .tiles
            .get(&key)
            .ok_or_else(|| Error::Invalid(format!("terrain {} lacks tile {key}", terrain.name)))?;
    }
    Ok(targets.len())
}

/// Pixels between map levels: the map's own setting, else tile height minus floor height.
pub fn level_height(m: &Tilemap, ts: &Sprite) -> Result<usize> {
    if m.level_height != 0 {
        return Ok(m.level_height);
    }
    let (_, th, _, _) = grid(ts)?;
    let [_, fh] = ts
        .iso_floor
        .ok_or_else(|| Error::Invalid("not an isometric tileset".into()))?;
    Ok(th.saturating_sub(fh))
}
