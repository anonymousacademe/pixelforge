//! The few Pillow `ImageDraw` primitives that marker drawing uses, reproduced integer for
//! integer (polygon fill and outline, wide lines), so previews match the Python version.
//! Coordinates are floats truncated toward zero, as Pillow's C layer does. Drawing writes the
//! color without blending, like `ImageDraw` on an RGBA image.

use crate::Image;

type Ink = [u8; 4];

/// Pillow's ROUND_UP: round half away from zero.
fn round_up(f: f64) -> i64 {
    if f >= 0.0 { (f + 0.5f32 as f64).floor() as i64 } else { -((f.abs() + 0.5f32 as f64).floor() as i64) }
}

/// Pillow's ROUND_DOWN: round half toward zero.
fn round_down(f: f64) -> i64 {
    if f >= 0.0 { (f - 0.5f32 as f64).ceil() as i64 } else { -((f.abs() - 0.5f32 as f64).ceil() as i64) }
}

#[derive(Clone, Copy)]
struct Edge {
    xmin: i32,
    xmax: i32,
    ymin: i32,
    ymax: i32,
    x0: i32,
    y0: i32,
    dx: f32,
}

impl Edge {
    fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Edge {
        let dx = if y0 == y1 { 0.0 } else { (x1 - x0) as f32 / (y1 - y0) as f32 };
        Edge { xmin: x0.min(x1), xmax: x0.max(x1), ymin: y0.min(y1), ymax: y0.max(y1), x0, y0, dx }
    }

    fn x_at(&self, y: i32) -> f32 {
        (y - self.y0) as f32 * self.dx + self.x0 as f32
    }
}

fn point(im: &mut Image, x: i64, y: i64, ink: Ink) {
    if x >= 0 && y >= 0 && (x as usize) < im.width && (y as usize) < im.height {
        im.put(x as usize, y as usize, ink);
    }
}

fn hline(im: &mut Image, x0: i64, y: i64, x1: i64, ink: Ink) {
    if y < 0 || y >= im.height as i64 || x1 < x0 {
        return;
    }
    for x in x0.max(0)..=x1.min(im.width as i64 - 1) {
        im.put(x as usize, y as usize, ink);
    }
}

/// Pillow's `polygon_generic` scanline fill for an edge list.
fn fill_edges(im: &mut Image, e: &[Edge], ink: Ink) {
    let mut ymin = im.height as i32 - 1;
    let mut ymax = 0;
    let mut table: Vec<&Edge> = Vec::new();
    for edge in e {
        ymin = ymin.min(edge.ymin);
        ymax = ymax.max(edge.ymax);
        if edge.ymin == edge.ymax {
            hline(im, edge.xmin as i64, edge.ymin as i64, edge.xmax as i64, ink);
            continue;
        }
        table.push(edge);
    }
    ymin = ymin.max(0);
    let ymax_true = ymax;
    ymax = ymax.min(im.height as i32 - 1);
    let mut xx: Vec<f32> = Vec::with_capacity(table.len() * 2);
    for y in ymin..=ymax {
        xx.clear();
        for (i, cur) in table.iter().enumerate() {
            if y < cur.ymin || y > cur.ymax {
                continue;
            }
            xx.push(cur.x_at(y));
            let last = xx.len() - 1;
            if y == cur.ymax && y < ymax_true {
                // Needed to draw consistent polygons.
                xx.push(xx[last]);
            } else if cur.dx != 0.0 && xx.len() % 2 == 1 && xx[last].round() == xx[last] {
                // Connect discontiguous corners.
                for (k, other) in table.iter().enumerate().take(i) {
                    if (cur.dx > 0.0 && other.dx <= 0.0) || (cur.dx < 0.0 && other.dx >= 0.0) {
                        continue;
                    }
                    let joins = (y == cur.ymin && y == other.ymin) || (y == cur.ymax && y == other.ymax);
                    if joins && xx[last] == other.x_at(y) {
                        let off = if y == ymax_true { -1 } else { 1 };
                        let a = cur.x_at(y + off);
                        let b = other.x_at(y + off);
                        let v = if y == cur.ymax {
                            if cur.dx > 0.0 { a.max(b) + 1.0 } else { a.min(b) - 1.0 }
                        } else if cur.dx > 0.0 {
                            a.min(b) - 1.0
                        } else {
                            a.max(b) + 1.0
                        };
                        if k < xx.len() {
                            xx[k] = v;
                        }
                        break;
                    }
                }
            }
        }
        xx.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let mut i = 1;
        while i < xx.len() {
            let x_end = round_down(xx[i] as f64);
            if x_end >= 0 {
                let x_start = round_up(xx[i - 1] as f64);
                if x_start < im.width as i64 {
                    hline(im, x_start, y as i64, x_end, ink);
                }
            }
            i += 2;
        }
    }
}

fn trunc(v: f64) -> i32 {
    v as i32
}

fn to_ints(pts: &[(f64, f64)]) -> Vec<(i32, i32)> {
    pts.iter().map(|&(x, y)| (trunc(x), trunc(y))).collect()
}

/// `ImageDraw.polygon(pts, fill=ink)`.
pub fn polygon_fill(im: &mut Image, pts: &[(f64, f64)], ink: Ink) {
    let p = to_ints(pts);
    if p.is_empty() {
        return;
    }
    let mut edges: Vec<Edge> = p.windows(2).map(|w| Edge::new(w[0].0, w[0].1, w[1].0, w[1].1)).collect();
    let (last, first) = (p[p.len() - 1], p[0]);
    if last != first {
        edges.push(Edge::new(last.0, last.1, first.0, first.1));
    }
    fill_edges(im, &edges, ink);
}

/// Pillow's `ImagingDrawLine` (width 1).
fn line1(im: &mut Image, (x0, y0): (i32, i32), (x1, y1): (i32, i32), ink: Ink) {
    let (mut x, mut y) = (x0 as i64, y0 as i64);
    let (mut dx, mut dy) = ((x1 - x0) as i64, (y1 - y0) as i64);
    let xs = if dx < 0 { dx = -dx; -1 } else { 1 };
    let ys = if dy < 0 { dy = -dy; -1 } else { 1 };
    if dx == 0 {
        for _ in 0..dy {
            point(im, x, y, ink);
            y += ys;
        }
    } else if dy == 0 {
        for _ in 0..dx {
            point(im, x, y, ink);
            x += xs;
        }
    } else if dx > dy {
        let n = dx;
        dy += dy;
        let mut e = dy - dx;
        dx += dx;
        for _ in 0..n {
            point(im, x, y, ink);
            if e >= 0 {
                y += ys;
                e -= dx;
            }
            e += dy;
            x += xs;
        }
    } else {
        let n = dy;
        dx += dx;
        let mut e = dx - dy;
        dy += dy;
        for _ in 0..n {
            point(im, x, y, ink);
            if e >= 0 {
                x += xs;
                e -= dy;
            }
            e += dx;
            y += ys;
        }
    }
    point(im, x, y, ink);
}

/// `ImageDraw.polygon(pts, outline=ink)` (width 1).
pub fn polygon_outline(im: &mut Image, pts: &[(f64, f64)], ink: Ink) {
    let p = to_ints(pts);
    for w in p.windows(2) {
        line1(im, w[0], w[1], ink);
    }
    if let (Some(&last), Some(&first)) = (p.last(), p.first()) {
        line1(im, last, first, ink);
    }
}

/// Pillow's `ImagingDrawWideLine`.
fn wide_line(im: &mut Image, (x0, y0): (i32, i32), (x1, y1): (i32, i32), width: i32, ink: Ink) {
    let (dx, dy) = ((x1 - x0) as f64, (y1 - y0) as f64);
    if dx == 0.0 && dy == 0.0 {
        point(im, x0 as i64, y0 as i64, ink);
        return;
    }
    let big = dx.hypot(dy);
    let small = (width - 1) as f64 / 2.0;
    let ratio_max = round_up(small) as f64 / big;
    let ratio_min = round_down(small) as f64 / big;
    let dxmin = round_down(ratio_min * dy) as i32;
    let dxmax = round_down(ratio_max * dy) as i32;
    let dymin = round_down(ratio_min * dx) as i32;
    let dymax = round_down(ratio_max * dx) as i32;
    let v = [(x0 - dxmin, y0 + dymax), (x1 - dxmin, y1 + dymax), (x1 + dxmax, y1 - dymin), (x0 + dxmax, y0 - dymin)];
    let edges: Vec<Edge> = (0..4).map(|i| Edge::new(v[i].0, v[i].1, v[(i + 1) % 4].0, v[(i + 1) % 4].1)).collect();
    fill_edges(im, &edges, ink);
}

/// `ImageDraw.line(pts, fill=ink, width=width)` without the curved joint, which Pillow only
/// adds for widths above 4.
pub fn line(im: &mut Image, pts: &[(f64, f64)], width: i32, ink: Ink) {
    let p = to_ints(pts);
    for w in p.windows(2) {
        if width <= 1 {
            line1(im, w[0], w[1], ink);
        } else {
            wide_line(im, w[0], w[1], width, ink);
        }
    }
}
