//! Sketch mode, ported unchanged from the Python `imaging.pixelize(mode="sketch")`: ink lines
//! on paper → a sprite whose lines stay connected. Paper is removed by a flood from a uniform
//! border, ink is dilated before downscaling (so thin lines survive) and thinned after, and fills
//! are voted from non-ink pixels. Matches the Python output pixel for pixel
//! (`tests/golden_pixelize`).

use std::collections::HashMap;

use super::pil;
use super::raster::{Plane, Rgb, RgbImage, RgbaImage, cell_edges, py_round};
use crate::color::{MAX_COLORS, Rgba, to_hex};
use crate::{Error, Result, Sprite};

/// Longest source side the Python pipeline works at.
pub const WORK_MAX: usize = 768;
const N4: [(isize, isize); 4] = [(0, -1), (-1, 0), (1, 0), (0, 1)];
/// In ring order.
const N8: [(isize, isize); 8] = [(-1, -1), (0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0)];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SketchBackground {
    /// Remove a uniform border colour (paper) if there is one.
    #[default]
    Auto,
    Keep,
    /// Same as Auto, but say so in the notes if none was found.
    Remove,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SketchOptions {
    /// Target size; one given keeps the aspect, both fit inside, neither = 32 wide.
    pub width: Option<usize>,
    pub height: Option<usize>,
    /// Colours to snap to; otherwise the result is reduced to `max_colors`.
    pub palette: Option<Vec<Rgba>>,
    pub max_colors: usize,
    pub outline: Option<Rgba>,
    pub background: SketchBackground,
}

impl Default for SketchOptions {
    fn default() -> Self {
        SketchOptions { width: None, height: None, palette: None, max_colors: 16, outline: None, background: SketchBackground::Auto }
    }
}

pub(crate) fn luma(c: Rgb) -> f64 {
    0.299 * c[0] as f64 + 0.587 * c[1] as f64 + 0.114 * c[2] as f64
}

/// RGB on white plus the alpha mask (thresholded at 128), or no mask if the image is opaque.
fn flatten(img: &RgbaImage) -> (RgbImage, Option<Plane>) {
    let (w, h) = (img.width, img.height);
    let px = img.data.as_chunks::<4>().0.iter();
    if !img.has_alpha() {
        return (RgbImage { w, h, px: px.map(|p| [p[0], p[1], p[2]]).collect() }, None);
    }
    let rgb = px.clone().map(|p| std::array::from_fn(|c| pil::blend(255, p[c], p[3]))).collect();
    let mask = px.map(|p| if p[3] >= 128 { 255 } else { 0 }).collect();
    (RgbImage { w, h, px: rgb }, Some(Plane { w, h, v: mask }))
}

/// Python's `ImageDraw.floodfill(image, xy, value, thresh)`: the 4-connected region around the
/// seed whose colours are within `thresh` (sum of channel differences) of the seed's colour.
fn floodfill(img: &mut RgbImage, x: usize, y: usize, value: Rgb, thresh: i32) {
    let diff = |a: Rgb, b: Rgb| (0..3).map(|i| (a[i] as i32 - b[i] as i32).abs()).sum::<i32>();
    let background = img.at(x, y);
    if diff(value, background) <= thresh {
        return;
    }
    img.px[y * img.w + x] = value;
    let mut stack = vec![(x, y)];
    while let Some((x, y)) = stack.pop() {
        for (dx, dy) in [(1isize, 0isize), (-1, 0), (0, 1), (0, -1)] {
            let (s, t) = (x as isize + dx, y as isize + dy);
            if s < 0 || t < 0 || s >= img.w as isize || t >= img.h as isize {
                continue;
            }
            let i = t as usize * img.w + s as usize;
            if img.px[i] != value && diff(img.px[i], background) <= thresh {
                img.px[i] = value;
                stack.push((s as usize, t as usize));
            }
        }
    }
}

/// Foreground mask (255 = keep) if the border is a (near) uniform colour, e.g. paper; else None.
/// Floods inward from the border, so enclosed areas of the paper colour stay in the subject.
pub(crate) fn background_mask(rgb: &RgbImage, notes: &mut Vec<String>) -> Option<Plane> {
    let (w, h) = (rgb.w, rgb.h);
    let border: Vec<(usize, usize)> = (0..w)
        .map(|x| (x, 0))
        .chain((0..w).map(|x| (x, h - 1)))
        .chain((0..h).map(|y| (0, y)))
        .chain((0..h).map(|y| (w - 1, y)))
        .collect();
    let bucket = |c: Rgb| [c[0] / 16, c[1] / 16, c[2] / 16];
    let mut counts: Vec<([u8; 3], usize)> = Vec::new();
    for &(x, y) in &border {
        let b = bucket(rgb.at(x, y));
        match counts.iter_mut().find(|(k, _)| *k == b) {
            Some(e) => e.1 += 1,
            None => counts.push((b, 1)),
        }
    }
    let (key, n) = counts.iter().fold(counts[0], |best, e| if e.1 > best.1 { *e } else { best });
    if (n as f64) < 0.8 * border.len() as f64 {
        return None;
    }
    let members: Vec<Rgb> = border.iter().map(|&(x, y)| rgb.at(x, y)).filter(|&c| bucket(c) == key).collect();
    let bg: Rgb = std::array::from_fn(|i| {
        let mut v: Vec<u8> = members.iter().map(|c| c[i]).collect();
        v.sort();
        v[v.len() / 2]
    });
    let mut marked = rgb.clone();
    let sentinel = if bg != [255, 0, 255] { [255, 0, 255] } else { [0, 255, 0] };
    let step = (border.len() / 400).max(1);
    for &(x, y) in border.iter().step_by(step) {
        let p = marked.at(x, y);
        if p != sentinel && (0..3).map(|i| (p[i] as i32 - bg[i] as i32).abs()).sum::<i32>() <= 60 {
            floodfill(&mut marked, x, y, sentinel, 60);
        }
    }
    let diff = |a: u8, b: u8| a.abs_diff(b);
    let v = marked
        .px
        .iter()
        .zip(&rgb.px)
        .map(|(m, o)| if pil::luma8([diff(m[0], o[0]), diff(m[1], o[1]), diff(m[2], o[2])]) != 0 { 0 } else { 255 })
        .collect();
    // Paper grain leaves a few unreached specks and ragged fringe; open the mask to drop them.
    let mask = pil::max_filter(&pil::min_filter(&Plane { w, h, v }, 3), 3);
    if mask.v.iter().all(|&v| v == 0) {
        return None;
    }
    let kind = if luma(bg) > 200.0 { "white" } else { "flat" };
    notes.push(format!("removed {kind} background #{:02x}{:02x}{:02x}", bg[0], bg[1], bg[2]));
    Some(mask)
}

/// Replace pixels that match none of their neighbours by the neighbours' most common value
/// (transparent counts, so specks vanish). `diagonal`: touching diagonally also counts as
/// connected, which keeps 1px diagonal lines intact. Python `_clean_orphans`.
pub fn clean_orphans<T: Copy + PartialEq>(grid: &mut [Vec<Option<T>>], diagonal: bool) -> usize {
    let h = grid.len();
    let w = grid.first().map_or(0, |r| r.len());
    let nb: &[(isize, isize)] = if diagonal { &N8 } else { &N4 };
    let inside = |x: isize, y: isize| x >= 0 && y >= 0 && x < w as isize && y < h as isize;
    let mut fixes = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let Some(c) = grid[y][x] else { continue };
            let around = nb.iter().map(|&(dx, dy)| (x as isize + dx, y as isize + dy)).filter(|&(a, b)| inside(a, b));
            if around.clone().any(|(a, b)| grid[b as usize][a as usize] == Some(c)) {
                continue;
            }
            let mut votes: Vec<(Option<T>, usize)> = Vec::new();
            for (a, b) in around {
                let v = grid[b as usize][a as usize];
                match votes.iter_mut().find(|(k, _)| *k == v) {
                    Some(e) => e.1 += 1,
                    None => votes.push((v, 1)),
                }
            }
            let Some(&(top, n)) = votes.iter().fold(None, |best: Option<&(Option<T>, usize)>, e| match best {
                Some(b) if b.1 >= e.1 => Some(b),
                _ => Some(e),
            }) else {
                continue;
            };
            if n >= 2 || top.is_none() {
                fixes.push((x, y, top));
            }
        }
    }
    for &(x, y, v) in &fixes {
        grid[y][x] = v;
    }
    fixes.len()
}

/// Thin 2px-wide ink lines to 1px. Only pixels outside every 3x3 solid block go, so filled
/// shapes keep their edges, and only when their 8-neighbourhood stays one connected arc, so
/// lines never break. Python `_thin_ink`.
fn thin_ink(ink: &mut [Vec<bool>]) -> usize {
    let h = ink.len();
    let w = ink[0].len();
    let mut removed = 0;
    for _ in 0..4 {
        let mut changed = false;
        for y in 0..h as isize {
            for x in 0..w as isize {
                let at = |ink: &[Vec<bool>], x: isize, y: isize| x >= 0 && y >= 0 && x < w as isize && y < h as isize && ink[y as usize][x as usize];
                if !ink[y as usize][x as usize] {
                    continue;
                }
                let clump = [(1, 1), (-1, 1), (1, -1), (-1, -1)].iter().any(|&(sx, sy)| at(ink, x + sx, y) && at(ink, x, y + sy) && at(ink, x + sx, y + sy));
                if !clump {
                    continue;
                }
                let solid = (-2..=0).any(|a| (-2..=0).any(|b| (0..3).all(|i| (0..3).all(|j| at(ink, x + a + i, y + b + j)))));
                if solid {
                    continue;
                }
                let ring: Vec<bool> = N8.iter().map(|&(dx, dy)| at(ink, x + dx, y + dy)).collect();
                let arcs = (0..8).filter(|&i| ring[i] && !ring[(i + 7) % 8]).count();
                if arcs == 1 && ring.iter().filter(|&&r| r).count() >= 2 {
                    ink[y as usize][x as usize] = false;
                    removed += 1;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    removed
}

/// Python `_outline`: every empty pixel 4-touching a filled one gets `color`.
pub fn outline<T: Copy>(grid: &mut [Vec<Option<T>>], color: T) {
    let h = grid.len();
    let w = grid.first().map_or(0, |r| r.len());
    let mut add = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if grid[y][x].is_none()
                && N4.iter().any(|&(dx, dy)| {
                    let (a, b) = (x as isize + dx, y as isize + dy);
                    a >= 0 && b >= 0 && a < w as isize && b < h as isize && grid[b as usize][a as usize].is_some()
                })
            {
                add.push((x, y));
            }
        }
    }
    for (x, y) in add {
        grid[y][x] = Some(color);
    }
}

/// The weighted-RGB distance of `palette.nearest`, first on ties (Python `_snap`).
fn snap(c: Rgb, pal: &[Rgb]) -> usize {
    let (r, g, b) = (c[0] as f64, c[1] as f64, c[2] as f64);
    let dist = |p: &Rgb| {
        let rm = (r + p[0] as f64) / 2.0;
        (2.0 + rm / 256.0) * (r - p[0] as f64).powi(2) + 4.0 * (g - p[1] as f64).powi(2) + (2.0 + (255.0 - rm) / 256.0) * (b - p[2] as f64).powi(2)
    };
    let mut best = (0, f64::INFINITY);
    for (i, p) in pal.iter().enumerate() {
        let d = dist(p);
        if d < best.1 {
            best = (i, d);
        }
    }
    best.0
}

/// Crop boxes of the cell grid (edges rounded like Python, at least 1px each).
fn cell_boxes(w: usize, h: usize, cols: usize, rows: usize) -> Vec<Vec<(usize, usize, usize, usize)>> {
    let (xs, ys) = (cell_edges(w, cols), cell_edges(h, rows));
    (0..rows).map(|y| (0..cols).map(|x| (xs[x], ys[y], xs[x + 1].max(xs[x] + 1), ys[y + 1].max(ys[y] + 1))).collect()).collect()
}

/// Turn an ink sketch into a pixel-art sprite. Returns the sprite and notes about what was done.
pub fn pixelize_sketch(img: &RgbaImage, name: &str, opts: &SketchOptions) -> Result<(Sprite, Vec<String>)> {
    let mut notes = Vec::new();
    let (mut rgb, mut alpha) = flatten(img);
    if rgb.w.max(rgb.h) > WORK_MAX {
        let f = WORK_MAX as f64 / rgb.w.max(rgb.h) as f64;
        let (w, h) = ((py_round(rgb.w as f64 * f) as usize).max(1), (py_round(rgb.h as f64 * f) as usize).max(1));
        rgb = rgb.per_channel(|p| pil::resize_box(p, w, h));
        alpha = alpha.map(|a| pil::resize_nearest(&a, w, h));
    }
    rgb = pil::autocontrast(&rgb, 1); // paper to true white, ink to black

    let mut mask = alpha;
    if mask.is_none() && opts.background != SketchBackground::Keep {
        mask = background_mask(&rgb, &mut notes);
        if mask.is_none() && opts.background == SketchBackground::Remove {
            notes.push("no uniform background found to remove".into());
        }
    }
    if let Some(m) = &mask {
        let (x0, y0, x1, y1) = m.bbox().ok_or_else(|| Error::Invalid("Nothing left after removing the background".into()))?;
        rgb = rgb.crop(x0, y0, x1, y1);
        mask = Some(m.crop(x0, y0, x1, y1));
    }

    // Target size, content inside a 1px margin.
    let (mut width, height) = (opts.width.filter(|&v| v > 0), opts.height.filter(|&v| v > 0));
    if width.is_none() && height.is_none() {
        width = Some(32);
    }
    let (aw, ah) = (width.map(|v| v as i64 - 2), height.map(|v| v as i64 - 2));
    if aw.is_some_and(|v| v < 1) || ah.is_some_and(|v| v < 1) {
        return Err(Error::Invalid("width/height must be at least 3 (1px margin on each side)".into()));
    }
    let ratio = rgb.h as f64 / rgb.w as f64;
    let (cols, rows) = match (aw, ah) {
        (Some(aw), Some(ah)) => {
            if aw as f64 * ratio <= ah as f64 {
                (aw, py_round(aw as f64 * ratio).max(1))
            } else {
                (py_round(ah as f64 / ratio).max(1), ah)
            }
        }
        (Some(aw), None) => (aw, py_round(aw as f64 * ratio).max(1)),
        (None, Some(ah)) => (py_round(ah as f64 / ratio).max(1), ah),
        (None, None) => unreachable!(),
    };
    let (cols, rows) = (cols as usize, rows as usize);
    let (sw, sh) = (width.unwrap_or(cols + 2), height.unwrap_or(rows + 2));
    if sw > 512 || sh > 512 {
        return Err(Error::Invalid(format!("Target {sw}x{sh} is over the 512x512 limit")));
    }
    if cols > rgb.w || rows > rgb.h {
        notes.push("source is smaller than the target; result will be blocky".into());
    }

    let boxes = cell_boxes(rgb.w, rgb.h, cols, rows);
    let frac_of = |p: &Plane, b: &(usize, usize, usize, usize)| {
        let c = p.crop(b.0, b.1, b.2, b.3);
        c.v.iter().map(|&v| v as u64).sum::<u64>() as f64 / (255.0 * (c.w * c.h).max(1) as f64)
    };
    let opaque: Vec<Vec<bool>> = match &mask {
        Some(m) => boxes.iter().map(|row| row.iter().map(|b| frac_of(m, b) >= 0.5).collect()).collect(),
        None => vec![vec![true; cols]; rows],
    };

    let pal_rgb: Option<Vec<Rgb>> = opts.palette.as_ref().map(|p| p.iter().map(|c| [c[0], c[1], c[2]]).collect());
    let mut cells: Vec<Vec<Option<Rgb>>> = vec![vec![None; cols]; rows];

    // Ink = dark and unsaturated; coloured marks are fills. Dilate ink to ~0.75 cell wide so a
    // thin line still fills >30% of the cells it crosses, then a cell is ink above that.
    let cw = rgb.w as f64 / cols as f64;
    let dark = Plane { w: rgb.w, h: rgb.h, v: rgb.px.iter().map(|&c| if pil::luma8(c) < 120 { 255 } else { 0 }).collect() };
    let mut inkm = Plane {
        w: rgb.w,
        h: rgb.h,
        v: rgb.px.iter().zip(&dark.v).map(|(&c, &d)| if d != 0 && pil::hsv_sat(c) < 90 { 255 } else { 0 }).collect(),
    };
    let grow = (cw * 0.75) as usize / 2 * 2 + 1;
    if grow > 1 {
        inkm = pil::max_filter(&inkm, grow.min(49));
    }
    let mut ink: Vec<Vec<bool>> = boxes.iter().map(|row| row.iter().map(|b| frac_of(&inkm, b) >= 0.3).collect()).collect();
    let thinned = thin_ink(&mut ink);
    if thinned > 0 {
        notes.push(format!("thinned {thinned} doubled line pixels"));
    }
    // Fill colours from non-ink pixels only, so ink doesn't muddy them.
    let fills = rgb.per_channel(|p| pil::rank_filter(p, 3, 4));
    let ncol = if pal_rgb.is_some() { 64 } else { opts.max_colors.clamp(2, 15) };
    let (qp, q) = pil::quantize_mediancut(&fills.px, ncol);
    for (y, row) in boxes.iter().enumerate() {
        for (x, &(x0, y0, x1, y1)) in row.iter().enumerate() {
            if !opaque[y][x] {
                continue;
            }
            let mut votes: Vec<(u32, usize)> = Vec::new();
            let mut all: Vec<(u32, usize)> = Vec::new();
            for yy in y0..y1 {
                for xx in x0..x1 {
                    // Outside the image Pillow's crop gives index 0 and "ink" (not-ink = 0).
                    let inside = xx < rgb.w && yy < rgb.h;
                    let qi = if inside { q[yy * rgb.w + xx] } else { 0 };
                    let not_ink = inside && inkm.at(xx, yy) == 0;
                    for (list, take) in [(&mut votes, not_ink), (&mut all, true)] {
                        if take {
                            match list.iter_mut().find(|(k, _)| *k == qi) {
                                Some(e) => e.1 += 1,
                                None => list.push((qi, 1)),
                            }
                        }
                    }
                }
            }
            let pick = if votes.is_empty() { &all } else { &votes };
            let top = pick.iter().fold(pick[0], |b, e| if e.1 > b.1 { *e } else { b });
            cells[y][x] = Some(qp[top.0 as usize]);
        }
    }
    // Ink colour: the darkest palette colour, or the sketch's actual ink colour.
    let inkpx: Vec<Rgb> = rgb.px.iter().zip(&dark.v).filter(|(_, d)| **d != 0).map(|(c, _)| *c).collect();
    let mean: Rgb = if inkpx.is_empty() {
        [20, 20, 30]
    } else {
        std::array::from_fn(|i| (inkpx.iter().map(|c| c[i] as u64).sum::<u64>() / inkpx.len() as u64) as u8)
    };
    let ink_c = match &pal_rgb {
        Some(p) => *p.iter().fold(&p[0], |b, c| if luma(*c) < luma(*b) { c } else { b }),
        None if luma(mean) > 80.0 => [26, 28, 44],
        None => mean,
    };
    for y in 0..rows {
        for x in 0..cols {
            if ink[y][x] {
                cells[y][x] = Some(ink_c);
            }
        }
    }

    notes.push(format!("sketch mode, {cols}x{rows} content"));
    let removed = clean_orphans(&mut cells, true);
    if removed > 0 {
        notes.push(format!("removed {removed} orphan pixels"));
    }

    if let Some(pal) = &pal_rgb {
        let mut cache: HashMap<Rgb, usize> = HashMap::new();
        for c in cells.iter_mut().flatten().flatten() {
            *c = pal[*cache.entry(*c).or_insert_with(|| snap(*c, pal))];
        }
        notes.push(format!("snapped to {} palette colors", pal.len()));
    } else {
        let mut used: Vec<Rgb> = cells.iter().flatten().flatten().copied().collect();
        used.sort();
        used.dedup();
        let limit = opts.max_colors.min(MAX_COLORS);
        if used.len() > limit {
            let opaque_px: Vec<Rgb> = cells.iter().flatten().flatten().copied().collect();
            let fill: Rgb = std::array::from_fn(|i| (opaque_px.iter().map(|c| c[i] as u64).sum::<u64>() / opaque_px.len() as u64) as u8);
            let flat: Vec<Rgb> = cells.iter().flatten().map(|c| c.unwrap_or(fill)).collect();
            let (qpal, idx) = pil::quantize_mediancut(&flat, limit);
            for (i, c) in cells.iter_mut().flatten().enumerate() {
                if c.is_some() {
                    *c = Some(qpal[idx[i] as usize]);
                }
            }
            let mut n: Vec<Rgb> = cells.iter().flatten().flatten().copied().collect();
            n.sort();
            n.dedup();
            notes.push(format!("reduced to {} colors", n.len()));
        }
    }

    // Place into the final canvas (centred; the 1px margin is implicit).
    let (ox, oy) = ((sw - cols) / 2, (sh - rows) / 2);
    let mut canvas: Vec<Vec<Option<Rgb>>> = vec![vec![None; sw]; sh];
    for y in 0..rows {
        for x in 0..cols {
            canvas[oy + y][ox + x] = cells[y][x];
        }
    }
    if let Some(o) = opts.outline {
        outline(&mut canvas, [o[0], o[1], o[2]]);
        notes.push(format!("outlined silhouette with {}", to_hex(o)));
    }

    let colors: Vec<Rgb> = match (&pal_rgb, &opts.palette) {
        (Some(p), Some(given)) if given.len() <= MAX_COLORS => p.clone(),
        _ => {
            let mut used: Vec<Rgb> = canvas.iter().flatten().flatten().copied().collect();
            used.sort();
            used.dedup();
            used.sort_by(|a, b| luma(*a).total_cmp(&luma(*b)));
            if used.len() > MAX_COLORS {
                return Err(Error::Invalid(format!("Result has {} colors; lower max_colors to {MAX_COLORS} or less", used.len())));
            }
            used
        }
    };
    let palette: Vec<Rgba> = match (&opts.palette, &pal_rgb) {
        (Some(given), Some(_)) if given.len() <= MAX_COLORS => given.clone(),
        _ => colors.iter().map(|c| [c[0], c[1], c[2], 255]).collect(),
    };
    let lookup: HashMap<Rgb, u8> = colors.iter().enumerate().map(|(i, c)| (*c, i as u8 + 1)).collect(); // later duplicates win, as in Python
    let pixels = canvas.iter().flatten().map(|c| c.map_or(0, |c| lookup[&c])).collect();
    Ok((super::new_sprite(name, sw, sh, palette, vec![pixels]), notes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orphan_cleanup() {
        let mut cells: Vec<Vec<Option<Rgb>>> = vec![vec![None; 5]; 5];
        cells[2][2] = Some([1, 1, 1]); // lone speck
        cells[4] = vec![Some([9, 9, 9]); 5];
        assert_eq!(clean_orphans(&mut cells, false), 1);
        assert_eq!(cells[2][2], None);
        let mut diag: Vec<Vec<Option<Rgb>>> = vec![vec![None; 4]; 4];
        for (i, row) in diag.iter_mut().enumerate() {
            row[i] = Some([0, 0, 0]);
        }
        assert_eq!(clean_orphans(&mut diag, true), 0); // diagonal lines are connected
    }

    #[test]
    fn thin_ink_keeps_lines_connected() {
        let mut ink = vec![vec![false; 8]; 8];
        for row in &mut ink[3..5] {
            row[1..7].fill(true);
        }
        let n = thin_ink(&mut ink);
        assert!(n > 0);
        assert!((1..7).all(|x| ink[3][x] || ink[4][x]));
    }
}
