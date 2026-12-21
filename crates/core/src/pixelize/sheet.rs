//! Sheet slicing (FINDINGS §7 feature 3): split a sheet into frames or tiles by a grid (columns ×
//! rows, offset, gutters) or by transparent gutters (turnaround and walk sheets).

use super::raster::Plane;

/// A rectangle in source pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Rect {
    pub fn new(x: usize, y: usize, w: usize, h: usize) -> Rect {
        Rect { x, y, w, h }
    }

    /// The same rectangle in an image scaled by `f`, at least 1×1.
    pub fn scaled(&self, f: f64) -> Rect {
        let x0 = (self.x as f64 * f).floor() as usize;
        let y0 = (self.y as f64 * f).floor() as usize;
        let x1 = ((self.x + self.w) as f64 * f).ceil() as usize;
        let y1 = ((self.y + self.h) as f64 * f).ceil() as usize;
        Rect::new(x0, y0, (x1 - x0).max(1), (y1 - y0).max(1))
    }

    pub fn clip(&self, w: usize, h: usize) -> Rect {
        let (x0, y0) = (self.x.min(w.saturating_sub(1)), self.y.min(h.saturating_sub(1)));
        Rect::new(x0, y0, self.w.min(w - x0).max(1), self.h.min(h - y0).max(1))
    }
}

/// Regular grid slicing: `cols` × `rows` cells after skipping `offset` px, with `gutter` px
/// between cells. Cell size is whatever is left, split evenly.
pub fn grid_rects(width: usize, height: usize, cols: usize, rows: usize, offset: (usize, usize), gutter: (usize, usize)) -> Vec<Rect> {
    let (cols, rows) = (cols.max(1), rows.max(1));
    let cw = width.saturating_sub(offset.0 + (cols - 1) * gutter.0) / cols;
    let ch = height.saturating_sub(offset.1 + (rows - 1) * gutter.1) / rows;
    if cw == 0 || ch == 0 {
        return vec![];
    }
    (0..rows).flat_map(|r| (0..cols).map(move |c| Rect::new(offset.0 + c * (cw + gutter.0), offset.1 + r * (ch + gutter.1), cw, ch))).collect()
}

/// Runs of `true` separated by gaps of at least `min_gap` falses: (start, end) pairs.
fn runs(occ: &[bool], min_gap: usize) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (i, &o) in occ.iter().enumerate() {
        if !o {
            continue;
        }
        match out.last_mut() {
            Some(last) if i - last.1 < min_gap => last.1 = i + 1,
            _ => out.push((i, i + 1)),
        }
    }
    out
}

/// Frames by transparent gutters in a subject mask: bands of rows first, then columns within
/// each band, each tightened to its content. Specks under 2% of the biggest frame's pixel count
/// are dropped. Row-major order.
pub fn gutter_rects(mask: &Plane, min_gap: usize) -> Vec<Rect> {
    let on = |x: usize, y: usize| mask.at(x, y) != 0;
    let rows: Vec<bool> = (0..mask.h).map(|y| (0..mask.w).any(|x| on(x, y))).collect();
    let mut found = Vec::new();
    for (y0, y1) in runs(&rows, min_gap.max(1)) {
        let cols: Vec<bool> = (0..mask.w).map(|x| (y0..y1).any(|y| on(x, y))).collect();
        for (x0, x1) in runs(&cols, min_gap.max(1)) {
            let ys: Vec<usize> = (y0..y1).filter(|&y| (x0..x1).any(|x| on(x, y))).collect();
            let (ty0, ty1) = (ys[0], ys[ys.len() - 1] + 1);
            let count = (ty0..ty1).map(|y| (x0..x1).filter(|&x| on(x, y)).count()).sum::<usize>();
            found.push((Rect::new(x0, ty0, x1 - x0, ty1 - ty0), count));
        }
    }
    let biggest = found.iter().map(|f| f.1).max().unwrap_or(0);
    found.into_iter().filter(|f| f.1 * 50 >= biggest).map(|f| f.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_with_offset_and_gutters() {
        let r = grid_rects(100, 50, 3, 2, (4, 2), (2, 4));
        assert_eq!(r.len(), 6);
        assert_eq!(r[0], Rect::new(4, 2, 30, 22));
        assert_eq!(r[1], Rect::new(36, 2, 30, 22));
        assert_eq!(r[5], Rect::new(68, 28, 30, 22));
    }

    #[test]
    fn gutters_split_figures_and_drop_specks() {
        let mut m = Plane::new(40, 20, 0);
        let mut fill = |x0: usize, y0: usize, x1: usize, y1: usize| {
            for y in y0..y1 {
                for x in x0..x1 {
                    m.v[y * 40 + x] = 255;
                }
            }
        };
        fill(2, 3, 10, 18);
        fill(14, 5, 22, 18);
        fill(30, 2, 38, 18);
        fill(25, 0, 26, 1); // speck
        let r = gutter_rects(&m, 2);
        assert_eq!(r, vec![Rect::new(2, 3, 8, 15), Rect::new(14, 5, 8, 13), Rect::new(30, 2, 8, 16)]);
    }
}
