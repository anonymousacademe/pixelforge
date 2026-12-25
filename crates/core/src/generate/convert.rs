//! Generated images → pixelforge sprites. Output from pixel-native services is already true
//! pixel art, so this only locks colours (to the project palette, or the images' own colours),
//! places frames, names animations and builds auto-tiling terrains.

use std::collections::{BTreeMap, HashMap};

use serde_json::{Value, json};

use crate::autotile::generate_autotile;
use crate::color::{MAX_COLORS, Rgba};
use crate::pixelize::new_sprite;
use crate::pixelize::oklab::{self, Lab};
use crate::pixelize::{RgbaImage, colors};
use crate::sprite::Tag;
use crate::{Error, Result, Sprite};

fn opaque(c: [u8; 4]) -> bool {
    c[3] >= 128
}

fn lab(c: [u8; 4]) -> Lab {
    oklab::from_rgb([c[0], c[1], c[2]])
}

/// Lock every frame to one palette: `palette` if given, else the frames' own colours (reduced to
/// at most `max` with k-means when there are more). Returns the palette actually used and each
/// frame's indices (0 = transparent).
pub fn lock(frames: &[&RgbaImage], palette: Option<&[Rgba]>, max: usize) -> (Vec<Rgba>, Vec<Vec<u8>>) {
    let max = max.clamp(1, MAX_COLORS);
    let mut counts: HashMap<[u8; 3], usize> = HashMap::new();
    for f in frames {
        for c in f.data.as_chunks::<4>().0 {
            if c[3] >= 128 {
                *counts.entry([c[0], c[1], c[2]]).or_default() += 1;
            }
        }
    }
    let candidates: Vec<Rgba> = match palette {
        Some(p) if !p.is_empty() => p.iter().map(|c| [c[0], c[1], c[2], 255]).collect(),
        _ => {
            let mut own: Vec<([u8; 3], usize)> = counts.iter().map(|(k, v)| (*k, *v)).collect();
            own.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            if own.len() <= max {
                own.iter().map(|(c, _)| [c[0], c[1], c[2], 255]).collect()
            } else {
                // Weighted sample: each colour once per share of pixels, so big areas win.
                let total: usize = own.iter().map(|o| o.1).sum();
                let mut pts = Vec::new();
                for (c, n) in &own {
                    let reps = ((*n as f64 / total as f64) * 4000.0).ceil() as usize;
                    pts.extend(std::iter::repeat_n(oklab::from_rgb(*c), reps.max(1)));
                }
                colors::kmeans(&pts, max, 12)
                    .into_iter()
                    .map(|l| {
                        let c = oklab::to_rgb(l);
                        [c[0], c[1], c[2], 255]
                    })
                    .collect()
            }
        }
    };
    let labs: Vec<Lab> = candidates.iter().map(|c| lab(*c)).collect();
    let mut memo: HashMap<[u8; 3], usize> = HashMap::new();
    let mut used = vec![false; candidates.len()];
    let picked: Vec<Vec<Option<usize>>> = frames
        .iter()
        .map(|f| {
            f.data
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&c| {
                    opaque(c).then(|| {
                        let i = *memo.entry([c[0], c[1], c[2]]).or_insert_with(|| oklab::nearest(lab(c), &labs));
                        used[i] = true;
                        i
                    })
                })
                .collect()
        })
        .collect();
    // Keep only the colours in use, in candidate order.
    let mut remap = vec![0u8; candidates.len()];
    let mut out = Vec::new();
    for (i, c) in candidates.iter().enumerate() {
        if used[i] && out.len() < MAX_COLORS {
            out.push(*c);
            remap[i] = out.len() as u8;
        }
    }
    let frames = picked.into_iter().map(|f| f.into_iter().map(|p| p.map_or(0, |i| remap[i])).collect()).collect();
    (out, frames)
}

/// Bottom-most opaque row of a frame, and the centre of the opaque pixels in its bottom 3 rows.
pub fn feet(px: &[u8], w: usize, h: usize) -> Option<(usize, usize)> {
    let bottom = (0..h).rev().find(|&y| px[y * w..(y + 1) * w].iter().any(|&p| p != 0))?;
    let xs: Vec<usize> = (bottom.saturating_sub(2)..=bottom).flat_map(|y| (0..w).filter(move |&x| px[y * w + x] != 0)).collect();
    Some(((xs.iter().sum::<usize>() as f64 / xs.len() as f64).round() as usize, bottom))
}

fn pivot_slice(x: usize, y: usize) -> Value {
    json!([{"name": "pivot", "keys": [{"frame": 0, "x": x, "y": y, "w": 1, "h": 1, "pivot": [0, 0]}], "color": "#ff4060"}])
}

fn mirror(img: &RgbaImage) -> RgbaImage {
    let mut out = RgbaImage::new(img.width, img.height);
    for y in 0..img.height {
        for x in 0..img.width {
            out.put(img.width - 1 - x, y, img.pixel(x, y));
        }
    }
    out
}

/// One frame (index rows) placed at an offset on a bigger canvas.
struct Placed {
    px: Vec<u8>,
    w: usize,
    h: usize,
    at: (i64, i64),
}

/// Put frames on one canvas big enough for all of them; returns the canvas size and the offset
/// that was added to every `at`.
fn compose(frames: &[Placed]) -> (usize, usize, (i64, i64), Vec<Vec<u8>>) {
    let x0 = frames.iter().map(|f| f.at.0).min().unwrap_or(0);
    let y0 = frames.iter().map(|f| f.at.1).min().unwrap_or(0);
    let x1 = frames.iter().map(|f| f.at.0 + f.w as i64).max().unwrap_or(1);
    let y1 = frames.iter().map(|f| f.at.1 + f.h as i64).max().unwrap_or(1);
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let cels = frames
        .iter()
        .map(|f| {
            let mut c = vec![0u8; w * h];
            let (ox, oy) = ((f.at.0 - x0) as usize, (f.at.1 - y0) as usize);
            for y in 0..f.h {
                for x in 0..f.w {
                    let v = f.px[y * f.w + x];
                    if v != 0 {
                        c[(oy + y) * w + ox + x] = v;
                    }
                }
            }
            c
        })
        .collect();
    (w, h, (-x0, -y0), cels)
}

/// A still image as a sprite, with a pivot at its feet.
pub fn image_sprite(name: &str, img: &RgbaImage, palette: Option<&[Rgba]>) -> Sprite {
    frames_sprite(name, std::slice::from_ref(img), None, 100, palette)
}

/// Frames (same size or not, centred) as one sprite, optionally tagged, with a pivot at the
/// first frame's feet.
pub fn frames_sprite(name: &str, frames: &[RgbaImage], tag: Option<&str>, duration: u32, palette: Option<&[Rgba]>) -> Sprite {
    let refs: Vec<&RgbaImage> = frames.iter().collect();
    let (pal, idx) = lock(&refs, palette, MAX_COLORS);
    let (mw, mh) = (frames.iter().map(|f| f.width).max().unwrap_or(1), frames.iter().map(|f| f.height).max().unwrap_or(1));
    let placed: Vec<Placed> = frames
        .iter()
        .zip(idx)
        .map(|(f, px)| Placed { px, w: f.width, h: f.height, at: (((mw - f.width) / 2) as i64, ((mh - f.height) / 2) as i64) })
        .collect();
    let (w, h, _, cels) = compose(&placed);
    let pivot = feet(&cels[0], w, h).unwrap_or((w / 2, h.saturating_sub(1)));
    let n = cels.len();
    let mut s = new_sprite(name, w, h, pal, cels);
    s.durations = vec![duration; n];
    if let Some(t) = tag {
        s.tags = vec![Tag { name: t.into(), start: 0, end: n - 1, direction: "forward".into() }];
    }
    s.extra.insert("slices".into(), pivot_slice(pivot.0, pivot.1));
    s
}

/// Our direction names, PixelLab's, and the direction to mirror when it's missing.
pub const DIRECTIONS: [(&str, &str, &str); 8] = [
    ("down", "south", "south"),
    ("up", "north", "north"),
    ("left", "west", "east"),
    ("right", "east", "west"),
    ("down_left", "south-west", "south-east"),
    ("down_right", "south-east", "south-west"),
    ("up_left", "north-west", "north-east"),
    ("up_right", "north-east", "north-west"),
];

fn duration_for(tag: &str) -> u32 {
    match tag {
        "idle" => 150,
        "run" | "sprint" => 80,
        _ => 100,
    }
}

/// One animation of a character: its tag name and its frames per PixelLab direction.
pub type Clips = BTreeMap<String, Vec<RgbaImage>>;

/// A character sheet: tags `<anim>_<dir>` (dir = down, up, left, right and, for 8 directions,
/// down_left ...). Missing east-side clips are mirrored from the west side. Without an idle
/// animation, `idle_<dir>` is the still rotation. Every animation's first frame stands on one
/// shared ground point (the pivot), so walking doesn't jitter between directions.
pub fn character_sprite(name: &str, rotations: &BTreeMap<String, RgbaImage>, animations: &[(String, Clips)], directions: u8, palette: Option<&[Rgba]>) -> Result<Sprite> {
    let dirs: &[(&str, &str, &str)] = match directions {
        8 => &DIRECTIONS[..],
        2 => &DIRECTIONS[2..4],
        _ => &DIRECTIONS[..4],
    };
    let mut clips: Vec<(String, Vec<RgbaImage>)> = Vec::new();
    let get = |c: &Clips, ours: &str| -> Option<Vec<RgbaImage>> {
        let (_, pl, other) = dirs.iter().find(|d| d.0 == ours)?;
        c.get(*pl).cloned().or_else(|| c.get(*other).map(|f| f.iter().map(mirror).collect()))
    };
    let has_idle = animations.iter().any(|(t, _)| t == "idle");
    let mut order: Vec<&(String, Clips)> = animations.iter().filter(|(t, _)| t == "idle").collect();
    order.extend(animations.iter().filter(|(t, _)| t != "idle"));
    if !has_idle {
        for (ours, pl, other) in dirs {
            let still = rotations.get(*pl).cloned().or_else(|| rotations.get(*other).map(mirror));
            if let Some(img) = still {
                clips.push((format!("idle_{ours}"), vec![img]));
            }
        }
    }
    for (tag, c) in order {
        for (ours, pl, other) in dirs {
            match get(c, ours) {
                Some(f) if !f.is_empty() => clips.push((format!("{tag}_{ours}"), f)),
                _ if tag == "idle" => {
                    if let Some(img) = rotations.get(*pl).cloned().or_else(|| rotations.get(*other).map(mirror)) {
                        clips.push((format!("idle_{ours}"), vec![img]));
                    }
                }
                _ => {}
            }
        }
    }
    if clips.is_empty() {
        return Err(Error::Invalid("the character came back with no images".into()));
    }
    let all: Vec<&RgbaImage> = clips.iter().flat_map(|(_, f)| f.iter()).collect();
    let (pal, idx) = lock(&all, palette, MAX_COLORS);
    let mut placed = Vec::new();
    let mut tags = Vec::new();
    let mut durations = Vec::new();
    let mut k = 0;
    for (tag, frames) in &clips {
        let start = placed.len();
        // The clip's first frame's feet go to (0, 0); the whole clip moves together.
        let (fx, fy) = feet(&idx[k], frames[0].width, frames[0].height).unwrap_or((frames[0].width / 2, frames[0].height - 1));
        for f in frames {
            placed.push(Placed { px: idx[k].clone(), w: f.width, h: f.height, at: (-(fx as i64), -(fy as i64)) });
            k += 1;
        }
        let anim = tag.split('_').next().unwrap_or("");
        let still = frames.len() == 1;
        durations.extend(std::iter::repeat_n(if still { 500 } else { duration_for(anim) }, frames.len()));
        tags.push(Tag { name: tag.clone(), start, end: placed.len() - 1, direction: "forward".into() });
    }
    let (w, h, (px, py), cels) = compose(&placed);
    let mut s = new_sprite(name, w, h, pal, cels);
    s.durations = durations;
    s.tags = tags;
    s.extra.insert("slices".into(), pivot_slice(px as usize, py as usize));
    Ok(s)
}

/// One tile of a two-terrain corner (Wang) set: its image and which corners (NW, NE, SW, SE)
/// are the painted terrain.
pub struct WangTile {
    pub image: RgbaImage,
    pub corners: [bool; 4],
}

/// (vertical, horizontal, diagonal) neighbour of each auto-tile source role, in
/// [`crate::autotile::SOURCE_ROLES`] order: island, h-strip, v-strip, cross, fill.
const ROLE_NEIGHBOURS: [(bool, bool, bool); 5] =
    [(false, false, false), (false, true, false), (true, false, false), (true, true, false), (true, true, true)];

/// Build a tileset from a Wang corner set: tile 0 is the base fill, 1–5 the painted terrain's
/// auto-tile sources (each quarter cut from the Wang tile with the right corners), then its 47
/// blob tiles. `solid` marks what blocks movement in the game export.
fn set_solid_terrain(s: &mut Sprite, terrain: &str) {
    let props = s.extra.entry("terrain_props").or_insert_with(|| json!({}));
    if !props.is_object() {
        *props = json!({});
    }
    props[terrain] = json!({"solid": true});
}

/// A tileset's sheet as one RGBA image (visible layers of frame 0, bottom first).
fn sheet_image(s: &Sprite) -> RgbaImage {
    let mut img = RgbaImage::new(s.width, s.height);
    for (l, layer) in s.layers.iter().enumerate() {
        if !layer.visible {
            continue;
        }
        for (i, &p) in s.cels[l][0].pixels.iter().enumerate() {
            if p != 0 {
                img.put(i % s.width, i / s.width, s.color(p));
            }
        }
    }
    img
}

/// Add an auto-tiling terrain, from PixelLab corner tiles made on the same base, to an existing
/// tileset. Its tiles, terrains and properties stay where they are; the five source tiles go in
/// new rows after them, then the 47 generated tiles. Colours are locked over the whole sheet
/// (to `palette` if given), and layers are flattened.
pub fn add_wang_terrain(existing: &Sprite, terrain: &str, tiles: &[WangTile], painted_solid: bool, palette: Option<&[Rgba]>) -> Result<Sprite> {
    let (tw, th, cols, rows) = existing.tile_grid().ok_or_else(|| Error::Invalid(format!("{} is not a tileset", existing.name)))?;
    if existing.terrains.iter().any(|t| t.name == terrain) {
        return Err(Error::Invalid(format!("{} already has a terrain called {terrain}", existing.name)));
    }
    let (t, _, sources) = wang_parts(tiles)?;
    if t != tw || t != th {
        return Err(Error::Invalid(format!("the new tiles are {t} px but {} uses {tw}×{th}", existing.name)));
    }
    let sheet = sheet_image(existing);
    let start = cols * rows;
    let height = existing.height + sources.len().div_ceil(cols) * th;
    let mut img = RgbaImage::new(existing.width, height);
    for y in 0..existing.height {
        for x in 0..existing.width {
            img.put(x, y, sheet.pixel(x, y));
        }
    }
    for (k, src) in sources.iter().enumerate() {
        let (ox, oy) = (((start + k) % cols) * tw, ((start + k) / cols) * th);
        for y in 0..t {
            for x in 0..t {
                img.put(ox + x, oy + y, src.pixel(x, y));
            }
        }
    }
    let (pal, idx) = lock(&[&img], palette, MAX_COLORS);
    let mut s = new_sprite(&existing.name, existing.width, height, pal, idx);
    s.tile_size = existing.tile_size;
    s.terrains = existing.terrains.clone();
    s.tile_kinds = existing.tile_kinds.clone();
    s.wall_sets = existing.wall_sets.clone();
    s.extra = existing.extra.clone();
    let first = start as i32;
    generate_autotile(&mut s, terrain, &[first, first + 1, first + 2, first + 3, first + 4], None)?;
    if painted_solid {
        set_solid_terrain(&mut s, terrain);
    }
    Ok(s)
}

/// The base tile and the five source tiles (island, strips, cross, fill) cut from PixelLab's
/// corner tiles.
fn wang_parts(tiles: &[WangTile]) -> Result<(usize, RgbaImage, Vec<RgbaImage>)> {
    let t = tiles.first().ok_or_else(|| Error::Invalid("the tileset came back empty".into()))?.image.width;
    if t % 2 != 0 || tiles.iter().any(|w| w.image.width != t || w.image.height != t) {
        return Err(Error::Invalid("tiles must be square, even and all the same size".into()));
    }
    let q = t / 2;
    let find = |c: [bool; 4]| tiles.iter().find(|w| w.corners == c).ok_or_else(|| Error::Invalid(format!("no tile with corners {c:?} in the set")));
    let base = find([false; 4])?.image.clone();
    let mut sources = Vec::new();
    for (v, h, d) in ROLE_NEIGHBOURS {
        let mut img = RgbaImage::new(t, t);
        // For each quarter of the cell: the Wang tile whose corners match the neighbours, and
        // which of its quarters faces the cell's centre.
        let quarters = [
            ((0, 0), [d, v, h, true], (q, q)), // top-left: take the Wang tile's bottom-right
            ((q, 0), [v, d, true, h], (0, q)), // top-right: its bottom-left
            ((0, q), [h, true, d, v], (q, 0)), // bottom-left: its top-right
            ((q, q), [true, h, v, d], (0, 0)), // bottom-right: its top-left
        ];
        for ((dx, dy), corners, (sx, sy)) in quarters {
            let src = &find(corners)?.image;
            for y in 0..q {
                for x in 0..q {
                    img.put(dx + x, dy + y, src.pixel(sx + x, sy + y));
                }
            }
        }
        sources.push(img);
    }
    Ok((t, base, sources))
}

pub fn wang_tileset(name: &str, terrain: &str, tiles: &[WangTile], base_solid: bool, painted_solid: bool, palette: Option<&[Rgba]>) -> Result<Sprite> {
    let (t, base, sources) = wang_parts(tiles)?;
    let mut all: Vec<&RgbaImage> = vec![&base];
    all.extend(sources.iter());
    let (pal, idx) = lock(&all, palette, MAX_COLORS);
    let cols = 8;
    let mut px = vec![0u8; cols * t * t];
    for (k, tile) in idx.iter().enumerate() {
        for y in 0..t {
            for x in 0..t {
                px[y * cols * t + k * t + x] = tile[y * t + x];
            }
        }
    }
    let mut s = new_sprite(name, cols * t, t, pal, vec![px]);
    s.tile_size = Some([t, t]);
    generate_autotile(&mut s, terrain, &[1, 2, 3, 4, 5], None)?;
    if painted_solid {
        set_solid_terrain(&mut s, terrain);
    }
    if base_solid {
        s.extra.insert("tile_props".into(), json!({"0": {"solid": true}}));
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: usize, h: usize, c: [u8; 4]) -> RgbaImage {
        let mut i = RgbaImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                i.put(x, y, c);
            }
        }
        i
    }

    #[test]
    fn lock_keeps_true_pixels_and_caps_colours() {
        let mut a = RgbaImage::new(4, 1);
        a.put(0, 0, [255, 0, 0, 255]);
        a.put(1, 0, [0, 255, 0, 255]);
        a.put(2, 0, [0, 0, 255, 100]); // mostly transparent: dropped
        let (pal, f) = lock(&[&a], None, 16);
        assert_eq!(pal.len(), 2);
        assert_eq!(f[0][2], 0);
        assert_eq!(f[0][3], 0);
        assert_eq!(pal[f[0][0] as usize - 1], [255, 0, 0, 255]);
        // Locked to a palette: the nearest colour, only the used ones kept.
        let (pal, _) = lock(&[&a], Some(&[[250, 10, 10, 255], [10, 10, 10, 255], [20, 240, 20, 255]]), 16);
        assert_eq!(pal, [[250, 10, 10, 255], [20, 240, 20, 255]]);
        // Many colours are reduced.
        let mut g = RgbaImage::new(100, 1);
        for x in 0..100 {
            g.put(x, 0, [x as u8 * 2, 50, 200 - x as u8, 255]);
        }
        let (pal, _) = lock(&[&g], None, 8);
        assert!(pal.len() <= 8 && pal.len() >= 4, "{}", pal.len());
    }

    #[test]
    fn character_tags_mirror_and_pivot() {
        // A 6x8 figure whose feet are offset to the left, so mirroring is visible.
        let fig = |shade: u8| {
            let mut i = RgbaImage::new(6, 8);
            for y in 1..8 {
                i.put(1, y, [shade, 0, 0, 255]);
                i.put(2, y, [shade, 0, 0, 255]);
            }
            i.put(3, 3, [shade, 0, 0, 255]); // an arm on one side
            i
        };
        let mut rot = BTreeMap::new();
        for d in ["south", "north", "west", "east"] {
            rot.insert(d.to_string(), fig(200));
        }
        let mut walk = Clips::new();
        for d in ["south", "north", "west"] {
            walk.insert(d.to_string(), vec![fig(100), fig(150), fig(100), fig(150)]);
        }
        let s = character_sprite("hero", &rot, &[("walk".into(), walk)], 4, None).unwrap();
        let names: Vec<&str> = s.tags.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["idle_down", "idle_up", "idle_left", "idle_right", "walk_down", "walk_up", "walk_left", "walk_right"]);
        assert_eq!(s.frame_count(), 4 + 16);
        let right = s.tags.iter().find(|t| t.name == "walk_right").unwrap();
        let left = s.tags.iter().find(|t| t.name == "walk_left").unwrap();
        let px = |f: usize| s.cels[0][f].pixels.clone();
        assert_ne!(px(right.start), px(left.start), "east is the mirrored west");
        assert_eq!(s.durations[0], 500);
        assert_eq!(s.durations[right.start], 100);
        // Every clip's feet land on the pivot.
        let pivot = &s.extra["slices"][0]["keys"][0];
        let (pxv, pyv) = (pivot["x"].as_u64().unwrap() as usize, pivot["y"].as_u64().unwrap() as usize);
        for t in &s.tags {
            assert_eq!(feet(&s.cels[0][t.start].pixels, s.width, s.height), Some((pxv, pyv)), "{}", t.name);
        }
    }

    /// 16 Wang tiles like real ones: the corner terrains blend across the tile (bilinear), so the
    /// painted terrain grows from its corners.
    fn wang_set(base: [u8; 4], painted: [u8; 4]) -> Vec<WangTile> {
        let (grass, water) = (base, painted);
        let mut tiles = Vec::new();
        for n in 0..16u8 {
            let corners = [n & 1 != 0, n & 2 != 0, n & 4 != 0, n & 8 != 0];
            let f = |b: bool| if b { 1.0 } else { 0.0 };
            let mut img = solid(16, 16, grass);
            for y in 0..16 {
                for x in 0..16 {
                    let (u, w) = ((x as f64 + 0.5) / 16.0, (y as f64 + 0.5) / 16.0);
                    let v = (1.0 - u) * (1.0 - w) * f(corners[0]) + u * (1.0 - w) * f(corners[1]) + (1.0 - u) * w * f(corners[2]) + u * w * f(corners[3]);
                    if v > 0.5 {
                        img.put(x, y, water);
                    }
                }
            }
            tiles.push(WangTile { image: img, corners });
        }
        tiles
    }

    #[test]
    fn a_second_terrain_joins_the_tileset() {
        let (grass, water, dirt) = ([40, 160, 40, 255], [40, 60, 200, 255], [150, 100, 50, 255]);
        let mut s = wang_tileset("ground", "water", &wang_set(grass, water), false, true, None).unwrap();
        s.extra.insert("tile_props".into(), json!({"0": {"note": "kept"}}));
        let before = s.tile_count();
        let water_tiles = s.terrains[0].tiles.clone();
        let t = add_wang_terrain(&s, "path", &wang_set(grass, dirt), false, None).unwrap();
        assert_eq!(t.terrains.len(), 2);
        assert_eq!(t.terrains[0].tiles, water_tiles, "the water terrain keeps its tiles");
        assert_eq!(t.terrains[1].name, "path");
        assert_eq!(t.palette.len(), 3);
        assert_eq!(t.extra["terrain_props"]["water"]["solid"], true);
        assert!(t.extra["terrain_props"].get("path").is_none(), "the path is walkable");
        assert_eq!(t.extra["tile_props"]["0"]["note"], "kept");
        let px = |i: usize, x: usize, y: usize| {
            let (ox, oy) = t.tile_origin(i).unwrap();
            t.color(t.cels[0][0].pixels[(oy + y) * t.width + ox + x])
        };
        assert_eq!(px(0, 8, 8), grass, "base fill unchanged");
        assert_eq!(px(5, 0, 0), water, "water fill source unchanged");
        assert_eq!(px(before + 4, 3, 3), dirt, "the new fill source");
        assert_eq!(px(before, 8, 8), dirt, "the new island");
        assert!(add_wang_terrain(&t, "path", &wang_set(grass, dirt), false, None).is_err(), "no duplicate names");
    }

    #[test]
    fn wang_set_becomes_an_autotile_terrain() {
        let (grass, water) = ([40, 160, 40, 255], [40, 60, 200, 255]);
        let tiles = wang_set(grass, water);
        let s = wang_tileset("pond", "water", &tiles, false, true, None).unwrap();
        assert_eq!(s.tile_size, Some([16, 16]));
        assert_eq!(s.terrains.len(), 1);
        assert_eq!(s.terrains[0].tiles.len(), 47);
        assert_eq!(s.palette.len(), 2);
        assert_eq!(s.extra["terrain_props"]["water"]["solid"], true);
        // The fill source is all water; the island is water in the middle quarter-cells only.
        let tile_px = |i: usize, x: usize, y: usize| {
            let (ox, oy) = s.tile_origin(i).unwrap();
            s.color(s.cels[0][0].pixels[(oy + y) * s.width + ox + x])
        };
        assert_eq!(tile_px(0, 8, 8), grass, "base fill");
        assert_eq!(tile_px(5, 0, 0), water, "fill source");
        assert_eq!(tile_px(5, 0, 15), water, "fill source corner");
        assert_eq!(tile_px(1, 8, 8), water, "island centre");
        assert_eq!(tile_px(1, 0, 0), grass, "island corner");
        assert_eq!(tile_px(1, 15, 15), grass, "island corner");
    }
}
