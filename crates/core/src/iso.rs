//! Isometric (2:1 dimetric) pixel-art geometry: diamonds, boxes, walls, textured faces.
//! Ported from the Python version's `iso.py`, with the same results pixel for pixel.
//!
//! Every shape is a polygon with integer vertices and edges that are exactly 2:1 or vertical,
//! filled by testing pixel centers. Such edges never pass through a pixel center, so fills are
//! unambiguous: adjacent faces share edges with no gaps or double-drawn pixels, edges get the
//! classic clean 2-pixel stair steps, and floor diamonds tile exactly on a (W/2, H/2) step.
//!
//! Screen axes: grid +x runs down-right (2 px right, 1 px down per unit), grid +y runs down-left.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use crate::ops::Canvas;
use crate::{Error, Result};

/// A screen pixel (or polygon vertex).
pub type Point = (i64, i64);

/// Even-odd point-in-polygon test.
fn inside(poly: &[Point], px: f64, py: f64) -> bool {
    let mut inside = false;
    let n = poly.len();
    for i in 0..n {
        let ((x1, y1), (x2, y2)) = (poly[i], poly[(i + 1) % n]);
        let (x1, y1, x2, y2) = (x1 as f64, y1 as f64, x2 as f64, y2 as f64);
        if (y1 > py) != (y2 > py) {
            let xc = x1 + (py - y1) * (x2 - x1) / (y2 - y1);
            if px < xc {
                inside = !inside;
            }
        }
    }
    inside
}

/// Pixels whose centers lie inside the polygon, row by row.
pub fn raster(poly: &[Point]) -> Vec<Point> {
    let (Some(x0), Some(x1)) = (poly.iter().map(|p| p.0).min(), poly.iter().map(|p| p.0).max()) else {
        return Vec::new();
    };
    let (y0, y1) = (poly.iter().map(|p| p.1).min().unwrap_or(0), poly.iter().map(|p| p.1).max().unwrap_or(0));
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

/// A face of an iso box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    Top,
    Left,
    Right,
}

impl FromStr for Face {
    type Err = Error;
    fn from_str(s: &str) -> Result<Face> {
        match s {
            "top" => Ok(Face::Top),
            "left" => Ok(Face::Left),
            "right" => Ok(Face::Right),
            _ => Err(Error::Invalid(format!("Unknown face {s:?}; use top, left, right"))),
        }
    }
}

/// One value per box face (colors, textures).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PerFace<T> {
    pub top: T,
    pub left: T,
    pub right: T,
}

impl<T> PerFace<T> {
    pub fn get(&self, face: Face) -> &T {
        match face {
            Face::Top => &self.top,
            Face::Left => &self.left,
            Face::Right => &self.right,
        }
    }
}

/// Palette index per face; a side face without its own color takes the top's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceColors {
    pub top: u8,
    pub left: Option<u8>,
    pub right: Option<u8>,
}

impl FaceColors {
    /// The color a face is painted with.
    pub fn get(&self, face: Face) -> u8 {
        match face {
            Face::Top => self.top,
            Face::Left => self.left.unwrap_or(self.top),
            Face::Right => self.right.unwrap_or(self.top),
        }
    }
}

/// An iso box. (x, y) is the screen pixel of the footprint's top (back) corner at ground level;
/// a and b are footprint lengths in grid units along +x (down-right) and +y (down-left), each
/// unit being 2 px across and 1 px down; h is the height in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IsoBox {
    pub x: i64,
    pub y: i64,
    pub a: i64,
    pub b: i64,
    pub h: i64,
}

impl IsoBox {
    pub fn new(x: i64, y: i64, a: i64, b: i64, h: i64) -> IsoBox {
        IsoBox { x, y, a, b, h }
    }

    /// Footprint corners at ground level: top, right, bottom, left.
    pub fn ground(&self) -> [Point; 4] {
        let t = (self.x, self.y);
        let r = (self.x + 2 * self.a, self.y + self.a);
        let bo = (self.x + 2 * self.a - 2 * self.b, self.y + self.a + self.b);
        let l = (self.x - 2 * self.b, self.y + self.b);
        [t, r, bo, l]
    }

    /// Face polygons: the top, then (if the box has height) the left and right sides.
    pub fn faces(&self) -> Vec<(Face, [Point; 4])> {
        let [t, r, bo, l] = self.ground();
        let up = |p: Point| (p.0, p.1 - self.h);
        let mut faces = vec![(Face::Top, [up(t), up(r), up(bo), up(l)])];
        if self.h > 0 {
            faces.push((Face::Left, [up(l), up(bo), bo, l]));
            faces.push((Face::Right, [up(bo), up(r), r, bo]));
        }
        faces
    }

    /// One face's polygon, if the box has it.
    pub fn face(&self, face: Face) -> Option<[Point; 4]> {
        self.faces().into_iter().find(|f| f.0 == face).map(|f| f.1)
    }
}

/// The full floor diamond of a tile whose image is tile_w x img_h (floor at the bottom).
pub fn floor_box(tile_w: i64, tile_h: i64, img_h: i64, ox: i64, oy: i64) -> IsoBox {
    let units = tile_w.div_euclid(4);
    IsoBox::new(ox + tile_w.div_euclid(2), oy + img_h - tile_h, units, units, 0)
}

/// Which back edge of a cell a wall stands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    /// From the top corner to the left corner, facing grid -x.
    West,
    /// From the top corner to the right corner, facing grid -y.
    North,
}

impl Side {
    pub fn name(self) -> &'static str {
        match self {
            Side::West => "west",
            Side::North => "north",
        }
    }
}

impl FromStr for Side {
    type Err = Error;
    fn from_str(s: &str) -> Result<Side> {
        match s {
            "west" => Ok(Side::West),
            "north" => Ok(Side::North),
            _ => Err(Error::Invalid("side must be 'west' or 'north'".into())),
        }
    }
}

/// An X-COM style wall slab along a cell's back edge.
#[allow(clippy::too_many_arguments)]
pub fn wall_box(side: Side, tile_w: i64, tile_h: i64, img_h: i64, height: i64, thickness: i64, ox: i64, oy: i64) -> IsoBox {
    let f = floor_box(tile_w, tile_h, img_h, ox, oy);
    match side {
        Side::West => IsoBox::new(f.x, f.y, thickness, f.b, height),
        Side::North => IsoBox::new(f.x, f.y, f.a, thickness, height),
    }
}

// --- face coordinates & textures ---------------------------------------------------

/// (s, v) on a face: s runs along the face in grid units, v is pixels up (side faces) or the
/// second grid axis (top face). Used to lay textures in correct perspective.
pub fn face_coords(b: &IsoBox, face: Face, x: i64, y: i64) -> (f64, f64) {
    let [t, _, bo, l] = b.ground();
    let (cx, cy) = (x as f64 + 0.5, y as f64 + 0.5);
    match face {
        Face::Left => {
            let s = (cx - l.0 as f64) / 2.0;
            (s, (l.1 as f64 + s) - cy)
        }
        Face::Right => {
            let s = (cx - bo.0 as f64) / 2.0;
            (s, (bo.1 as f64 - s) - cy)
        }
        Face::Top => {
            // Invert the projection (dx = 2a - 2b, dy = a + b) from the raised top corner.
            let (dx, dy) = (cx - t.0 as f64, cy - (t.1 - b.h) as f64);
            ((dx / 2.0 + dy) / 2.0, (dy - dx / 2.0) / 2.0)
        }
    }
}

/// Face textures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pattern {
    Brick,
    Planks,
    Panels,
    /// Top faces: square floor tiles.
    Tiles,
    /// Irregular blocks: brick with varying lengths.
    Stone,
}

impl FromStr for Pattern {
    type Err = Error;
    fn from_str(s: &str) -> Result<Pattern> {
        match s {
            "brick" => Ok(Pattern::Brick),
            "planks" => Ok(Pattern::Planks),
            "panels" => Ok(Pattern::Panels),
            "tiles" => Ok(Pattern::Tiles),
            "stone" => Ok(Pattern::Stone),
            _ => Err(Error::Invalid(format!("Unknown pattern {s:?}; use brick, planks, panels, tiles, stone"))),
        }
    }
}

/// Python's float `%` (result takes the divisor's sign).
fn py_mod(a: f64, b: f64) -> f64 {
    let m = a % b;
    if m != 0.0 {
        if (b < 0.0) != (m < 0.0) { m + b } else { m }
    } else {
        0.0f64.copysign(b)
    }
}

/// Python's float `//`, as CPython computes it.
fn py_floordiv(a: f64, b: f64) -> f64 {
    let m = a % b;
    let mut div = (a - m) / b;
    if m != 0.0 && (b < 0.0) != (m < 0.0) {
        div -= 1.0;
    }
    if div != 0.0 {
        let mut f = div.floor();
        if div - f > 0.5 {
            f += 1.0;
        }
        f
    } else {
        0.0f64.copysign(a / b)
    }
}

/// 0 = base, 1 = line (mortar, seams), 2 = accent (rivets, lit or shaded edge of a brick).
/// Patterns repeat in face space, so they follow each face's perspective.
pub fn pattern(kind: Pattern, s: f64, v: f64, scale: i64) -> u8 {
    let sc = scale as f64;
    match kind {
        Pattern::Brick => {
            let (bh, bw) = (4.0 * sc, 4.0 * sc); // brick height px, length in grid units (8 px)
            let row = py_floordiv(v, bh) as i64;
            if py_mod(v, bh) < 1.0 {
                return 1;
            }
            let off = row.rem_euclid(2) as f64 * (bw / 2.0);
            if py_mod(s + off, bw) < 0.5 {
                return 1;
            }
            if py_mod(v, bh) >= bh - 1.0 {
                return 2;
            }
            0
        }
        Pattern::Planks => {
            let ph = 4.0 * sc;
            if py_mod(v, ph) < 1.0 {
                return 1;
            }
            if py_mod(v, ph) >= ph - 1.0 {
                return 2;
            }
            let board = py_floordiv(v, ph) as i64;
            if py_mod(s + (board * 5) as f64, 12.0 * sc) < 0.5 {
                return 1;
            }
            0
        }
        Pattern::Panels => {
            let (pw, ph) = (8.0 * sc, 12.0 * sc);
            let (ss, vv) = (py_mod(s, pw), py_mod(v, ph));
            if ss < 0.5 || vv < 1.0 {
                return 1;
            }
            if ((ss - 1.0).abs() < 0.5 || (ss - pw + 1.0).abs() < 0.5) && ((vv - 2.0).abs() < 0.6 || (vv - ph + 2.0).abs() < 0.6) {
                return 2; // rivets
            }
            0
        }
        Pattern::Tiles => {
            let n = 4.0 * sc;
            if py_mod(s, n) < 0.5 || py_mod(v, n) < 0.5 {
                return 1;
            }
            0
        }
        Pattern::Stone => {
            let bh = 5.0 * sc;
            let row = py_floordiv(v, bh) as i64;
            if py_mod(v, bh) < 1.0 {
                return 1;
            }
            const LENGTHS: [i64; 5] = [5, 3, 4, 6, 3];
            let acc = (row * 7).rem_euclid(5);
            let mut i = 0;
            let mut pos = s + row as f64 * 1.7;
            while pos > 0.0 {
                pos -= (LENGTHS[((acc + i) % 5) as usize] * scale) as f64;
                i += 1;
            }
            if pos > -0.5 {
                return 1;
            }
            0
        }
    }
}

/// A face texture: the pattern, its line color and optional accent color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Texture {
    pub pattern: Pattern,
    pub line: u8,
    pub accent: Option<u8>,
}

/// Textures per face (None = flat color).
pub type Textures = PerFace<Option<Texture>>;

/// Everything about painting boxes beyond their colors.
#[derive(Clone, Debug)]
pub struct PaintOptions {
    /// One silhouette around the union.
    pub outline: Option<u8>,
    /// Lit 1px rim along top-face front edges.
    pub highlight: Option<u8>,
    pub textures: Textures,
    pub scale: i64,
    /// Lay textures out in this box's coordinates (default: each box's own), so courses line up
    /// across segments.
    pub tex_box: Option<IsoBox>,
    /// (position, box) pairs for neighboring pieces that are not painted but take part in
    /// occlusion and the outline (inserted at `position` in back-to-front order), so where this
    /// piece meets a neighbor there's no outline and nothing the neighbor would hide.
    pub context: Vec<(usize, IsoBox)>,
    /// A side face's bottom edge takes the texture's line color, so a wall stacked on the one
    /// below reads as another mortar joint instead of a black seam.
    pub soft_base: bool,
}

impl Default for PaintOptions {
    fn default() -> Self {
        PaintOptions { outline: None, highlight: None, textures: Textures::default(), scale: 1, tex_box: None, context: Vec::new(), soft_base: false }
    }
}

/// Paint boxes back to front as one shape. Returns pixels painted (counting any that fall
/// outside the canvas, like the Python version).
pub fn paint_boxes(cel: &mut Canvas, boxes: &[IsoBox], colors: &FaceColors, opts: &PaintOptions) -> usize {
    let mut ordered: Vec<(IsoBox, bool)> = boxes.iter().map(|&b| (b, true)).collect();
    let mut context = opts.context.clone();
    context.sort_by_key(|c| std::cmp::Reverse(c.0)); // stable, like Python's sorted(reverse=True)
    for (pos, cb) in context {
        ordered.insert(pos.min(ordered.len()), (cb, false));
    }
    // Trim against the whole group's outer corners (segments, context neighbors, tex_box), not
    // each box's, so joints between pieces stay seamless.
    let group = ordered.iter().map(|o| o.0).chain(opts.tex_box);
    let lx = group.clone().map(|b| b.ground()[3].0).min().unwrap_or(0);
    let rx = group.map(|b| b.ground()[1].0).max().unwrap_or(0);
    let spans: Vec<(i64, i64)> = ordered.iter().map(|(b, _)| (b.ground()[3].0, b.ground()[1].0)).collect();
    let mut owner: HashMap<Point, (Face, usize)> = HashMap::new();
    for (i, (b, _)) in ordered.iter().enumerate() {
        let (bl, br) = spans[i];
        for (face, poly) in b.faces() {
            for p in raster(&poly) {
                // The top face's side tips sit 1 px inside its polygon corners; trim the side faces
                // to match so vertical edges line up with the tips instead of jutting out a pixel.
                if face != Face::Top && !(lx + 1..=rx - 2).contains(&p.0) {
                    continue;
                }
                // Same for a box's own end where no other piece continues past it (e.g. door jambs
                // without a lintel).
                if face != Face::Top
                    && !(bl + 1..=br - 2).contains(&p.0)
                    && !spans.iter().enumerate().any(|(j, &(a, c))| j != i && a < p.0 && p.0 < c)
                {
                    continue;
                }
                owner.insert(p, (face, i));
            }
        }
    }
    let mine: Vec<(Point, Face, usize)> =
        owner.iter().filter(|(_, (_, i))| ordered[*i].1).map(|(&p, &(f, i))| (p, f, i)).collect();
    for &((x, y), face, i) in &mine {
        if !cel.inside(x, y) {
            continue;
        }
        let mut c = colors.get(face);
        if let Some(tex) = opts.textures.get(face) {
            let b = opts.tex_box.unwrap_or(ordered[i].0);
            let (s, v) = face_coords(&b, face, x, y);
            match pattern(tex.pattern, s, v, opts.scale) {
                1 => c = tex.line,
                2 => {
                    if let Some(a) = tex.accent {
                        c = a;
                    }
                }
                _ => {}
            }
        }
        cel.put(x, y, c);
    }
    if let Some(hl) = opts.highlight {
        for &((x, y), face, _) in &mine {
            let below = owner.get(&(x, y + 1));
            if face == Face::Top && below.is_some_and(|b| b.0 != Face::Top) && cel.inside(x, y) {
                cel.put(x, y, hl);
            }
        }
    }
    if let Some(ol) = opts.outline {
        for &((x, y), face, _) in &mine {
            let open: Vec<(i64, i64)> =
                [(1, 0), (-1, 0), (0, 1), (0, -1)].into_iter().filter(|(dx, dy)| !owner.contains_key(&(x + dx, y + dy))).collect();
            if cel.inside(x, y) && !open.is_empty() {
                let tex = opts.textures.get(face);
                let c = match tex {
                    Some(t) if opts.soft_base && face != Face::Top && open == [(0, 1)] => t.line,
                    _ => ol,
                };
                cel.put(x, y, c);
            }
        }
    }
    mine.len()
}

/// One box: paint_boxes without context or a shared texture box.
pub fn paint_box(
    cel: &mut Canvas,
    b: IsoBox,
    colors: &FaceColors,
    outline: Option<u8>,
    highlight: Option<u8>,
    textures: &Textures,
    scale: i64,
) -> usize {
    let opts = PaintOptions { outline, highlight, textures: textures.clone(), scale, ..Default::default() };
    paint_boxes(cel, &[b], colors, &opts)
}

/// A door or window cut into a wall: along-wall start and width in grid units, height and sill
/// in px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opening {
    pub start: i64,
    pub width: i64,
    pub height: i64,
    pub sill: i64,
}

impl Opening {
    /// Read `{start, width, height, sill?}` as stored in a wall set's style.
    pub fn from_json(v: &serde_json::Value) -> Result<Opening> {
        let num = |k: &str| v.get(k).and_then(serde_json::Value::as_i64);
        match (num("start"), num("width"), num("height")) {
            (Some(start), Some(width), Some(height)) => Ok(Opening { start, width, height, sill: num("sill").unwrap_or(0) }),
            _ => Err(Error::Invalid(format!("Opening {v} needs integer start, width and height"))),
        }
    }
}

/// Split a wall box into segments around openings, ordered back to front so jambs overlap
/// correctly.
pub fn wall_segments(wall: &IsoBox, side: Side, openings: &[Opening]) -> Result<Vec<IsoBox>> {
    let length = if side == Side::West { wall.b } else { wall.a };
    let mut cuts = openings.to_vec();
    cuts.sort_by_key(|o| o.start);
    let mut segs: Vec<(i64, i64, i64, i64)> = Vec::new(); // (from, to, z0, z1)
    let mut pos = 0;
    for o in &cuts {
        let (s0, s1) = (o.start, o.start + o.width);
        let (sill, top) = (o.sill, o.sill + o.height);
        if !(0 <= s0 && s0 < s1 && s1 <= length) || s0 < pos || top > wall.h {
            return Err(Error::Invalid(format!(
                "Opening {o:?} doesn't fit a wall {length} units long and {} px tall",
                wall.h
            )));
        }
        if s0 > pos {
            segs.push((pos, s0, 0, wall.h));
        }
        if sill > 0 {
            segs.push((s0, s1, 0, sill));
        }
        if top < wall.h {
            segs.push((s0, s1, top, wall.h));
        }
        pos = s1;
    }
    if pos < length {
        segs.push((pos, length, 0, wall.h));
    }
    // Back to front: farther along the wall is nearer the viewer for both directions.
    Ok(segs
        .into_iter()
        .map(|(s0, s1, z0, z1)| match side {
            Side::West => IsoBox::new(wall.x - 2 * s0, wall.y + s0 - z0, wall.a, s1 - s0, z1 - z0),
            Side::North => IsoBox::new(wall.x + 2 * s0, wall.y + s0 - z0, s1 - s0, wall.b, z1 - z0),
        })
        .collect())
}

/// Which way a stair climbs: toward -y, -x, +y, +x.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClimbDir {
    North,
    West,
    South,
    East,
}

impl FromStr for ClimbDir {
    type Err = Error;
    fn from_str(s: &str) -> Result<ClimbDir> {
        match s {
            "north" => Ok(ClimbDir::North),
            "west" => Ok(ClimbDir::West),
            "south" => Ok(ClimbDir::South),
            "east" => Ok(ClimbDir::East),
            _ => Err(Error::Invalid(format!("Unknown direction {s:?}; use north, west, south, east"))),
        }
    }
}

/// A box on a cell's floor (f = its floor box) at grid offset (u0, v0), its base raised z px.
fn cell_box(f: &IsoBox, u0: i64, v0: i64, a: i64, b: i64, h: i64, z: i64) -> IsoBox {
    IsoBox::new(f.x + 2 * u0 - 2 * v0, f.y + u0 + v0 - z, a, b, h)
}

/// Solid steps across one cell, climbing toward `direction` from height z0, back to front.
pub fn stair_boxes(f: &IsoBox, direction: ClimbDir, z0: i64, steps: i64, step_h: i64) -> Vec<IsoBox> {
    let u = f.a;
    let mut out: Vec<IsoBox> = (0..steps)
        .map(|k| {
            // Python's round(): half to even.
            let lo = ((k * u) as f64 / steps as f64).round_ties_even() as i64;
            let hi = (((k + 1) * u) as f64 / steps as f64).round_ties_even() as i64;
            let (u0, v0, a, b) = match direction {
                ClimbDir::North => (0, u - hi, u, hi - lo),
                ClimbDir::South => (0, lo, u, hi - lo),
                ClimbDir::West => (u - hi, 0, hi - lo, u),
                ClimbDir::East => (lo, 0, hi - lo, u),
            };
            cell_box(f, u0, v0, a, b, z0 + (k + 1) * step_h, 0)
        })
        .collect();
    out.sort_by_key(|b| b.y); // top-corner ground y grows toward the viewer
    out
}

/// Two rails and rungs standing `gap` units off a cell's back edge (North: the ladder runs
/// along +x, West: along +y), back to front.
pub fn ladder_boxes(f: &IsoBox, side: Side, height: i64, gap: i64, rung_every: i64) -> Result<Vec<IsoBox>> {
    if rung_every <= 0 {
        return Err(Error::Invalid("rung_every must be positive".into()));
    }
    let u = f.a;
    let (r0, r1) = (u.div_euclid(4), u - u.div_euclid(4) - 1);
    let at = |s: i64, a: i64, h: i64, z: i64| match side {
        Side::North => cell_box(f, s, gap, a, 1, h, z),
        Side::West => cell_box(f, gap, s, 1, a, h, z),
    };
    let mut out = vec![at(r0, 1, height, 0)];
    let mut z = rung_every - 2;
    while z < height - 2 {
        out.push(at(r0 + 1, r1 - r0 - 1, 2, z));
        z += rung_every;
    }
    out.push(at(r1, 1, height, 0));
    Ok(out)
}

/// Direction of an iso line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineDir {
    DownRight,
    DownLeft,
    UpRight,
    UpLeft,
    Up,
    Down,
}

impl FromStr for LineDir {
    type Err = Error;
    fn from_str(s: &str) -> Result<LineDir> {
        match s {
            "dr" => Ok(LineDir::DownRight),
            "dl" => Ok(LineDir::DownLeft),
            "ur" => Ok(LineDir::UpRight),
            "ul" => Ok(LineDir::UpLeft),
            "up" => Ok(LineDir::Up),
            "down" => Ok(LineDir::Down),
            _ => Err(Error::Invalid(format!("Unknown direction {s:?}; use dr, dl, ur, ul, up, down"))),
        }
    }
}

/// A clean pixel-art iso line from (x, y): diagonals go 2 px across per 1 px vertical (in pairs),
/// Up/Down are vertical. length is in grid units for diagonals (2 px each) and pixels for
/// verticals. Returns the number of points (including any off the canvas).
pub fn line(cel: &mut Canvas, x: i64, y: i64, length: i64, direction: LineDir, color: u8) -> usize {
    let (dx, dy) = match direction {
        LineDir::DownRight => (1, 1),
        LineDir::DownLeft => (-1, 1),
        LineDir::UpRight => (1, -1),
        LineDir::UpLeft => (-1, -1),
        LineDir::Up => (0, -1),
        LineDir::Down => (0, 1),
    };
    let mut pts = Vec::new();
    for i in 0..length.max(0) {
        if dx == 0 {
            pts.push((x, y + dy * i));
        } else {
            pts.push((x + dx * 2 * i, y + dy * i));
            pts.push((x + dx * (2 * i + 1), y + dy * i));
        }
    }
    for &(px, py) in &pts {
        cel.put(px, py, color);
    }
    pts.len()
}

/// The pixels of a tile's floor diamond.
pub fn diamond_mask(tile_w: i64, tile_h: i64, img_h: i64) -> HashSet<Point> {
    let f = floor_box(tile_w, tile_h, img_h, 0, 0);
    f.face(Face::Top).map(|p| raster(&p).into_iter().collect()).unwrap_or_default()
}

/// A grid-corner sub-diamond of a floor tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Quadrant {
    /// Toward the NW = top corner.
    TL,
    /// NE = right corner.
    TR,
    /// SW = left corner.
    BL,
    /// SE = bottom corner.
    BR,
}

/// Which grid-corner sub-diamond a floor pixel belongs to. The four sub-diamonds are what the
/// autotiler assembles, like square quarters in top-down tiles.
pub fn quadrant_of(x: i64, y: i64, tile_w: i64, tile_h: i64, img_h: i64) -> Quadrant {
    let (tw, th, ih) = (tile_w as f64, tile_h as f64, img_h as f64);
    let (cx, cy) = (tw / 2.0, ih - th / 2.0);
    let (dx, dy) = ((x as f64 + 0.5 - cx) / (tw / 2.0), (y as f64 + 0.5 - cy) / (th / 2.0));
    let (gx, gy) = (dx + dy, dy - dx);
    match (gx < 0.0, gy < 0.0) {
        (true, true) => Quadrant::TL,
        (false, true) => Quadrant::TR,
        (true, false) => Quadrant::BL,
        (false, false) => Quadrant::BR,
    }
}

/// Pixel -> position inside the cell in grid space, u along +x and v along +y, each 0..1 over
/// the floor diamond (top corner = (0, 0)).
pub fn grid_uv(x: i64, y: i64, tile_w: i64, tile_h: i64, img_h: i64) -> (f64, f64) {
    let (tw, th, ih) = (tile_w as f64, tile_h as f64, img_h as f64);
    let (tx, ty) = (tw / 2.0, ih - th);
    let (dx, dy) = ((x as f64 + 0.5 - tx) / (tw / 2.0), (y as f64 + 0.5 - ty) / (th / 2.0));
    ((dx + dy) / 2.0, (dy - dx) / 2.0)
}
