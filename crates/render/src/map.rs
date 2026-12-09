//! Drawing a tilemap: orthogonal layer by layer; isometric level by level, flat layers first,
//! then walls and objects back to front.

use std::collections::{HashMap, HashSet};

use pixelforge_core::{Orientation, Sprite, Tilemap};

use crate::lighting::{Mask, PlacedUnit, cast_shadows, interior_cells, light_level};
use crate::{Image, composite};

#[derive(Clone, Debug)]
pub struct RenderOptions {
    /// Isometric: draw levels up to this one (X-COM style); None = all.
    pub top_level: Option<usize>,
    /// Orthogonal: leave out the roof layers, to see inside buildings.
    pub hide_roofs: bool,
    /// Isometric: lower the top shown level's walls that stand in front of rooms to stubs.
    pub cutaway: bool,
    /// Isometric: shade the floor pixels that walls and objects shadow.
    pub shadows: bool,
    /// Isometric: darken cells enclosed by walls and screen in the "light" markers.
    pub lighting: bool,
    /// Isometric lighting: how much darker rooms get (0 = not at all).
    pub indoor: f64,
    /// Isometric: characters drawn in their cells, for previews.
    pub units: Vec<PlacedUnit>,
}

impl Default for RenderOptions {
    fn default() -> Self {
        RenderOptions { top_level: None, hide_roofs: false, cutaway: false, shadows: false, lighting: false, indoor: 0.25, units: Vec::new() }
    }
}

pub fn render_map(m: &Tilemap, ts: &Sprite, opts: &RenderOptions) -> Image {
    let sheet = composite(ts, 0, None);
    let mut tiles = TileCache::new(ts, sheet);
    match m.orientation {
        Orientation::Orthogonal => render_ortho(m, ts, &mut tiles, opts),
        Orientation::Isometric => render_iso(m, ts, &mut tiles, opts),
    }
}

pub(crate) struct TileCache<'a> {
    ts: &'a Sprite,
    sheet: Image,
    cache: HashMap<i32, Image>,
}

impl<'a> TileCache<'a> {
    pub(crate) fn new(ts: &'a Sprite, sheet: Image) -> TileCache<'a> {
        TileCache { ts, sheet, cache: HashMap::new() }
    }

    pub(crate) fn get(&mut self, t: i32) -> Option<&Image> {
        if t < 0 || t as usize >= self.ts.tile_count() {
            return None;
        }
        if !self.cache.contains_key(&t) {
            let (tw, th, _, _) = self.ts.tile_grid()?;
            let (ox, oy) = self.ts.tile_origin(t as usize)?;
            self.cache.insert(t, self.sheet.crop(ox, oy, tw, th));
        }
        self.cache.get(&t)
    }
}

fn is_roof(t: &pixelforge_core::sprite::Terrain) -> bool {
    t.kind == "roof" || t.name.starts_with("roof")
}

fn render_ortho(m: &Tilemap, ts: &Sprite, tiles: &mut TileCache, opts: &RenderOptions) -> Image {
    let Some((tw, th, _, _)) = ts.tile_grid() else { return Image::new(1, 1) };
    let roofs: HashSet<&str> =
        if opts.hide_roofs { ts.terrains.iter().filter(|t| is_roof(t)).map(|t| t.name.as_str()).collect() } else { HashSet::new() };
    let mut out = Image::new(m.cols * tw, m.rows * th);
    for l in m.layers.iter().filter(|l| l.visible && !roofs.contains(l.name.as_str())) {
        for y in 0..m.rows {
            for x in 0..m.cols {
                if let Some(img) = tiles.get(l.get(m.cols, x, y)) {
                    out.alpha_composite(img, (x * tw) as i64, (y * th) as i64);
                }
            }
        }
    }
    out
}

/// Geometry of an isometric map: where each cell's tile image goes.
pub struct IsoGeom {
    pub tile_w: usize,
    pub tile_h: usize,
    pub floor_w: usize,
    pub floor_h: usize,
    pub level_h: usize,
    pub origin: (i64, i64),
    pub size: (usize, usize),
}

impl IsoGeom {
    pub fn new(m: &Tilemap, ts: &Sprite) -> Option<IsoGeom> {
        let (tw, th, _, _) = ts.tile_grid()?;
        let [fw, fh] = ts.iso_floor?;
        let lh = if m.level_height > 0 { m.level_height } else { th - fh };
        let levels_above = m.level_count() - 1;
        Some(IsoGeom {
            tile_w: tw,
            tile_h: th,
            floor_w: fw,
            floor_h: fh,
            level_h: lh,
            origin: (((m.rows - 1) * fw / 2) as i64, (th - fh + levels_above * lh) as i64),
            size: ((m.cols + m.rows) * fw / 2, (m.cols + m.rows) * fh / 2 + th - fh + levels_above * lh),
        })
    }

    /// Top-left of the tile image for cell (x, y) on a level.
    pub fn cell_xy(&self, x: usize, y: usize, level: usize) -> (i64, i64) {
        let (x, y) = (x as i64, y as i64);
        let (fw, fh) = (self.floor_w as i64, self.floor_h as i64);
        // Python's // floors; these products are never negative except (x - y), handled by div_euclid.
        (
            self.origin.0 + ((x - y) * fw).div_euclid(2),
            self.origin.1 + (x + y) * fh / 2 - (self.tile_h as i64 - fh) - (level * self.level_h) as i64,
        )
    }
}

/// Draw one tile of a cell onto `dst`, keeping the shadow floor mask and the indoor mask in step.
#[allow(clippy::too_many_arguments)]
fn put(
    dst: &mut Image,
    floor: &mut Option<Mask>,
    dark: &mut Option<Mask>,
    inside: &HashSet<(usize, usize)>,
    img: Option<&Image>,
    cell: (usize, usize),
    pos: (i64, i64),
    is_flat: bool,
) {
    let Some(img) = img else { return };
    dst.alpha_composite(img, pos.0, pos.1);
    if let (Some(floor), true) = (floor.as_mut(), is_flat) {
        floor.paste_solid(255, pos, img); // the pixels shadows may land on
    }
    if let Some(dark) = dark.as_mut() {
        // 255 inside rooms, 0 wherever a tile from outside is drawn over
        dark.paste_solid(if inside.contains(&cell) { 255 } else { 0 }, pos, img);
    }
}

fn render_iso(m: &Tilemap, ts: &Sprite, tiles: &mut TileCache, opts: &RenderOptions) -> Image {
    let Some(g) = IsoGeom::new(m, ts) else { return Image::new(1, 1) };
    let mut out = Image::new(g.size.0, g.size.1);
    let flat: HashSet<&str> = ["floor", "shadow"].into_iter().chain(ts.terrains.iter().map(|t| t.name.as_str())).collect();
    let last = opts.top_level.map_or(m.level_count() - 1, |t| t.min(m.level_count() - 1));
    let mut shade = HashMap::new();
    for level in 0..=last {
        // Cutaway falls back to the plain level if the wall set lacks a variant it needs.
        let cut = (opts.cutaway && level == last).then(|| pixelforge_core::walls::cutaway_layers(m, ts, level).ok()).flatten();
        // The top shown level's ceiling (edges of the floor above) hides with the floors above.
        let layers: Vec<_> = cut
            .as_deref()
            .unwrap_or(m.level_layers(level))
            .iter()
            .filter(|l| l.visible && !(l.name == "ceiling" && level == last && last < m.level_count() - 1))
            .collect();
        // With lighting each level is drawn on its own image, lit, then laid over the rest.
        let mut lit = opts.lighting.then(|| Image::new(g.size.0, g.size.1));
        let mut floor = opts.shadows.then(|| Mask::new(g.size.0, g.size.1));
        let mut dark = (opts.lighting && opts.indoor > 0.0).then(|| Mask::new(g.size.0, g.size.1));
        let inside = if dark.is_some() { interior_cells(m, ts, level) } else { HashSet::new() };
        {
            let dst = lit.as_mut().unwrap_or(&mut out);
            for l in layers.iter().filter(|l| flat.contains(l.name.as_str())) {
                for y in 0..m.rows {
                    for x in 0..m.cols {
                        put(dst, &mut floor, &mut dark, &inside, tiles.get(l.get(m.cols, x, y)), (x, y), g.cell_xy(x, y, level), true);
                    }
                }
            }
            let upright: Vec<_> = layers.iter().filter(|l| !flat.contains(l.name.as_str())).copied().collect();
            if let Some(floor) = floor.as_ref() {
                let casters: Vec<_> = upright.iter().copied().filter(|l| l.name != "ceiling").collect();
                cast_shadows(m, &g, level, &casters, tiles, &mut shade, floor, dst);
            }
            for d in 0..m.cols + m.rows - 1 {
                for x in d.saturating_sub(m.rows - 1)..m.cols.min(d + 1) {
                    let y = d - x;
                    for l in &upright {
                        put(dst, &mut floor, &mut dark, &inside, tiles.get(l.get(m.cols, x, y)), (x, y), g.cell_xy(x, y, level), false);
                    }
                    for u in opts.units.iter().filter(|u| (u.x, u.y, u.level) == (x, y, level)) {
                        let (cx, cy) = g.cell_xy(x, y, level);
                        let (ux, uy) = (cx + (g.floor_w / 2) as i64 - u.pivot.0, cy + g.tile_h as i64 - (g.floor_h / 2) as i64 - u.pivot.1);
                        dst.alpha_composite(&u.image, ux, uy);
                        if let Some(dark) = dark.as_mut() {
                            dark.paste_solid(if inside.contains(&(x, y)) { 255 } else { 0 }, (ux, uy), &u.image);
                        }
                    }
                }
            }
            if opts.lighting {
                light_level(m, ts, level, dst, dark.as_ref(), opts.indoor);
            }
        }
        if let Some(lit) = lit {
            out.alpha_composite(&lit, 0, 0);
        }
    }
    out
}
