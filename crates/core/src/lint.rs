//! Cleanup checks for common pixel-art problems, reported with coordinates.

use std::collections::HashSet;

use serde::Serialize;

use crate::color::to_hex;
use crate::sprite::Sprite;
use crate::{Error, Result};

/// At most this many findings of one kind are reported per frame; the rest become one summary line.
pub const MAX_PER_KIND: usize = 40;

const N8: [(i64, i64); 8] = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)];
const N4: [(i64, i64); 4] = [(0, -1), (-1, 0), (1, 0), (0, 1)];

/// One problem found in a frame. Serializes to the same dict the Python linter returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub kind: String,
    /// `warning` or `info`.
    pub severity: String,
    pub frame: usize,
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
    pub message: String,
}

/// The visible layers of a frame merged into palette indices, row-major (later layers win).
pub fn flatten(s: &Sprite, frame: usize) -> Vec<u8> {
    let mut out = vec![0u8; s.width * s.height];
    for (li, layer) in s.layers.iter().enumerate() {
        if !layer.visible {
            continue;
        }
        for (o, &v) in out.iter_mut().zip(&s.cels[li][frame].pixels) {
            if v != 0 {
                *o = v;
            }
        }
    }
    out
}

/// Counts in first-seen order (Python's `Counter` iteration order).
struct Counter<K: PartialEq> {
    items: Vec<(K, usize)>,
}

impl<K: PartialEq> Counter<K> {
    fn new() -> Self {
        Counter { items: Vec::new() }
    }
    fn add(&mut self, k: K) {
        match self.items.iter_mut().find(|(key, _)| *key == k) {
            Some((_, n)) => *n += 1,
            None => self.items.push((k, 1)),
        }
    }
    fn total(&self) -> usize {
        self.items.iter().map(|(_, n)| n).sum()
    }
    /// The first key with the highest count (what `most_common(1)` returns).
    fn most_common(&self) -> Option<(&K, usize)> {
        let mut best: Option<&(K, usize)> = None;
        for item in &self.items {
            if best.is_none_or(|b| item.1 > b.1) {
                best = Some(item);
            }
        }
        best.map(|(k, n)| (k, *n))
    }
}

/// Problems in one frame: isolated pixels, jaggies, outline clumps, clipped edges, rare and
/// off-palette colors, uneven iso edges, too many colors.
pub fn lint_frame(s: &Sprite, frame: usize, project_palette: Option<&[String]>) -> Result<Vec<Finding>> {
    if frame >= s.frame_count() {
        return Err(Error::Invalid(format!("No frame {frame}; {} has {} frames", s.name, s.frame_count())));
    }
    let px = flatten(s, frame);
    let (w, h) = (s.width, s.height);
    let mut issues: Vec<Finding> = Vec::new();
    let at = |x: i64, y: i64| -> u8 { if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h { px[y as usize * w + x as usize] } else { 0 } };
    let mut add = |kind: &str, sev: &str, x: i64, y: i64, msg: String, bw: i64, bh: i64| {
        issues.push(Finding { kind: kind.into(), severity: sev.into(), frame, x, y, w: bw, h: bh, message: msg });
    };

    // Outline color: the dominant color on the silhouette's edge, if there is a clear one.
    let mut edge = Counter::new();
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let c = at(x, y);
            if c != 0 && N4.iter().any(|(dx, dy)| at(x + dx, y + dy) == 0) {
                edge.add(c);
            }
        }
    }
    let mut outline = None;
    if let Some((&c, n)) = edge.most_common()
        && n as f64 >= 0.6 * edge.total() as f64
    {
        outline = Some(c);
    }

    let mut counts = Counter::new();
    for &v in &px {
        if v != 0 {
            counts.add(v);
        }
    }
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let c = at(x, y);
            if c == 0 {
                continue;
            }
            let same: Vec<(i64, i64)> = N8.iter().copied().filter(|(dx, dy)| at(x + dx, y + dy) == c).collect();
            if N8.iter().all(|(dx, dy)| at(x + dx, y + dy) == 0) {
                add("isolated", "warning", x, y, "Isolated pixel with nothing around it (stray?)".into(), 1, 1);
            } else if s.iso_floor.is_none() // in iso art, 2 px steps meeting vertical edges form L-corners by design
                && same.len() == 2
                && ((same[0].0.abs() == 0 && same[1].0.abs() == 1) || (same[0].0.abs() == 1 && same[1].0.abs() == 0))
                && (same[0].0 == 0 || same[0].1 == 0)
                && (same[1].0 == 0 || same[1].1 == 0)
            {
                // One horizontal + one vertical same-color neighbor: an L-corner in a 1px line.
                let sev = if Some(c) == outline { "warning" } else { "info" };
                add("jaggy", sev, x, y, "L-corner in a 1px line; removing this pixel makes the line cleaner".into(), 1, 1);
            }
            if outline == Some(c)
                && ((x + 1) as usize) < w
                && ((y + 1) as usize) < h
                && at(x + 1, y) == c
                && at(x, y + 1) == c
                && at(x + 1, y + 1) == c
                && (-1..=2).any(|dx| (-1..=2).any(|dy| at(x + dx, y + dy) == 0))
            {
                add("clump", "warning", x, y, "2x2 clump of outline color (doubled/thick outline)".into(), 2, 2);
            }
        }
    }

    if s.tile_size.is_none() && w > 0 && h > 0 {
        // tiles are supposed to touch their edges
        let top = (0..w).filter(|&x| px[x] != 0).count();
        let bottom = (0..w).filter(|&x| px[(h - 1) * w + x] != 0).count();
        let left = (0..h).filter(|&y| px[y * w] != 0).count();
        let right = (0..h).filter(|&y| px[y * w + w - 1] != 0).count();
        let (wi, hi) = (w as i64, h as i64);
        let sides = [
            ("top", top, (0, 0, wi, 1)),
            ("bottom", bottom, (0, hi - 1, wi, 1)),
            ("left", left, (0, 0, 1, hi)),
            ("right", right, (wi - 1, 0, 1, hi)),
        ];
        for (side, n, (bx, by, bw, bh)) in sides {
            if n > 0 {
                add("edge", "warning", bx, by, format!("{n} pixels touch the {side} edge; outlines there get clipped"), bw, bh);
            }
        }
    }

    let hex = |c: u8| to_hex(s.palette[c as usize - 1]);
    let points_of = |c: u8| -> Vec<(i64, i64)> {
        (0..h as i64).flat_map(|y| (0..w as i64).map(move |x| (x, y))).filter(|&(x, y)| at(x, y) == c).collect()
    };
    for &(c, n) in &counts.items {
        if n <= 2 {
            for (x, y) in points_of(c) {
                add("rare-color", "info", x, y, format!("Color {} is used by only {n} pixel(s); intentional?", hex(c)), 1, 1);
            }
        }
    }

    if let Some(pp) = project_palette.filter(|p| !p.is_empty()) {
        let allowed: HashSet<String> = pp.iter().map(|p| p.to_lowercase()).collect();
        for &(c, _) in &counts.items {
            if !allowed.contains(&hex(c).to_lowercase()) {
                let pts = points_of(c);
                add(
                    "off-palette",
                    "warning",
                    pts[0].0,
                    pts[0].1,
                    format!("Color {} ({} px) is not in the project palette", hex(c), pts.len()),
                    1,
                    1,
                );
            }
        }
    }

    if s.iso_floor.is_some() {
        iso_edges(s, &px, &mut add);
    }

    if counts.items.len() > 16 && s.tile_size.is_none() {
        // a tileset holds many materials; judge sprites only
        let msg = format!("{} colors in one frame; most sprites read better with fewer", counts.items.len());
        add("too-many-colors", "info", 0, 0, msg, w as i64, h as i64);
    }

    // Cap noisy kinds, keeping a count of what was dropped.
    let mut out = Vec::new();
    let mut seen: Vec<(String, usize)> = Vec::new();
    for i in issues {
        let n = match seen.iter_mut().find(|(k, _)| *k == i.kind) {
            Some((_, n)) => {
                *n += 1;
                *n
            }
            None => {
                seen.push((i.kind.clone(), 1));
                1
            }
        };
        if n <= MAX_PER_KIND {
            out.push(i);
        }
    }
    for (kind, n) in seen {
        if n > MAX_PER_KIND {
            out.push(Finding {
                message: format!("...and {} more {kind} issues", n - MAX_PER_KIND),
                kind,
                severity: "info".into(),
                frame,
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            });
        }
    }
    Ok(out)
}

/// Flag uneven steps in 2:1 silhouette edges. On a clean iso edge the outline moves exactly
/// 2 px sideways per row; a 1 or 3 px step in the middle of a diagonal run is a wobble.
fn iso_edges(s: &Sprite, px: &[u8], add: &mut impl FnMut(&str, &str, i64, i64, String, i64, i64)) {
    let (tw, th) = s.tile_size.map_or((s.width, s.height), |[a, b]| (a, b));
    if tw == 0 || th == 0 {
        return;
    }
    let mut organic: HashSet<i64> = HashSet::new();
    for tr in &s.terrains {
        organic.extend(tr.tiles.values().map(|&v| v as i64));
        organic.extend(tr.source.iter().map(|&v| v as i64));
    }
    // Wall pieces with a joined end stop where the next tile continues them; their open ends aren't edges.
    for ws in &s.wall_sets {
        organic.extend(ws.tiles.iter().filter(|(k, _)| k.as_str() != "post" && !k.ends_with(":0")).map(|(_, &v)| v as i64));
    }
    // Stairs are stepped on purpose.
    if let Some(props) = s.extra.get("tile_props").and_then(|v| v.as_object()) {
        for (t, p) in props {
            if p.get("climb").and_then(|c| c.as_str()) == Some("stairs")
                && let Ok(i) = t.parse::<i64>()
            {
                organic.insert(i);
            }
        }
    }
    let cols = s.width / tw;
    let mut ty = 0;
    while ty + th <= s.height {
        let mut tx = 0;
        while tx + tw <= s.width {
            if organic.contains(&(((ty / th) * cols + tx / tw) as i64)) {
                tx += tw;
                continue; // terrain edges are irregular on purpose
            }
            for side in ["left", "right"] {
                // (y, outermost x) per row of this tile
                let mut edge: Vec<(usize, Option<i64>)> = Vec::with_capacity(th);
                for y in ty..ty + th {
                    let xs = (tx..tx + tw).filter(|&x| px[y * s.width + x] != 0);
                    let v = if side == "left" { xs.min() } else { xs.max() };
                    edge.push((y, v.map(|x| x as i64)));
                }
                let mut flagged: HashSet<(i64, usize)> = HashSet::new();
                for i in 2..edge.len().saturating_sub(1) {
                    let (Some(e0), Some(e1), Some(e2), Some(e3)) = (edge[i - 2].1, edge[i - 1].1, edge[i].1, edge[i + 1].1) else {
                        continue;
                    };
                    let before2 = e1 - e0;
                    let before = e2 - e1;
                    let step = e3 - e2;
                    // Two clean 2 px steps establish a diagonal; a 1 or 3 px step continuing it is a wobble.
                    let on_diagonal = before2 == before && before.abs() == 2;
                    if on_diagonal && matches!(step.abs(), 1 | 3) && (step > 0) == (before > 0) {
                        let (y, x) = (edge[i + 1].0, e3);
                        if flagged.insert((x, y)) {
                            let msg = format!("Uneven step on a 2:1 {side} edge ({} px instead of 2)", step.abs());
                            add("iso-edge", "warning", x, y as i64, msg, 1, 1);
                        }
                    }
                }
            }
            tx += tw;
        }
        ty += th;
    }
}
