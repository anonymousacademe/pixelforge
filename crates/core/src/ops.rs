//! Drawing operations on one cel's pixels (row-major palette indices, `w` wide).
//! Ported from the Python version's `ops.py`, with the same results pixel for pixel.

use std::collections::VecDeque;

/// A mutable view of a cel's pixels.
pub struct Canvas<'a> {
    pub w: usize,
    pub h: usize,
    pub px: &'a mut [u8],
}

impl<'a> Canvas<'a> {
    pub fn new(w: usize, px: &'a mut [u8]) -> Canvas<'a> {
        let h = if w == 0 { 0 } else { px.len() / w };
        Canvas { w, h, px }
    }

    pub fn get(&self, x: i64, y: i64) -> Option<u8> {
        self.inside(x, y).then(|| self.px[y as usize * self.w + x as usize])
    }

    pub fn inside(&self, x: i64, y: i64) -> bool {
        x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h
    }

    /// Set one pixel; points outside the canvas are ignored.
    pub fn put(&mut self, x: i64, y: i64, idx: u8) {
        if self.inside(x, y) {
            self.px[y as usize * self.w + x as usize] = idx;
        }
    }

    pub fn pixels(&mut self, points: &[(i64, i64)], idx: u8) {
        for &(x, y) in points {
            self.put(x, y, idx);
        }
    }

    /// Bresenham line, endpoints included.
    pub fn line(&mut self, mut x0: i64, mut y0: i64, x1: i64, y1: i64, idx: u8) {
        let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
        let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
        let mut err = dx + dy;
        loop {
            self.put(x0, y0, idx);
            if x0 == x1 && y0 == y1 {
                return;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x0 += sx;
            }
            if e2 <= dx {
                err += dx;
                y0 += sy;
            }
        }
    }

    pub fn rect(&mut self, x: i64, y: i64, w: i64, h: i64, idx: u8, filled: bool) {
        for yy in y..y + h {
            for xx in x..x + w {
                if filled || yy == y || yy == y + h - 1 || xx == x || xx == x + w - 1 {
                    self.put(xx, yy, idx);
                }
            }
        }
    }

    /// Ellipse inscribed in the box (x, y, w, h).
    pub fn ellipse(&mut self, x: i64, y: i64, w: i64, h: i64, idx: u8, filled: bool) {
        if w <= 0 || h <= 0 {
            return;
        }
        let (rx, ry) = (w as f64 / 2.0, h as f64 / 2.0);
        let (cx, cy) = (x as f64 + rx, y as f64 + ry);
        let inside = |px: i64, py: i64| {
            ((px as f64 + 0.5 - cx) / rx).powi(2) + ((py as f64 + 0.5 - cy) / ry).powi(2) <= 1.0
        };
        for yy in y..y + h {
            for xx in x..x + w {
                if !inside(xx, yy) {
                    continue;
                }
                let edge = ![(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .all(|&(ox, oy)| inside(xx + ox, yy + oy));
                if filled || edge {
                    self.put(xx, yy, idx);
                }
            }
        }
    }

    /// Fill the 4-connected region under (x, y), or every pixel of that color when not
    /// `contiguous`. Returns how many pixels changed; None if the point is off the canvas.
    pub fn flood_fill(&mut self, x: i64, y: i64, idx: u8, contiguous: bool) -> Option<usize> {
        let target = self.get(x, y)?;
        if target == idx {
            return Some(0);
        }
        if !contiguous {
            return Some(self.replace_color(target, idx));
        }
        let mut count = 0;
        let mut q = VecDeque::from([(x, y)]);
        while let Some((px, py)) = q.pop_front() {
            if self.get(px, py) == Some(target) {
                self.put(px, py, idx);
                count += 1;
                q.extend([(px + 1, py), (px - 1, py), (px, py + 1), (px, py - 1)]);
            }
        }
        Some(count)
    }

    pub fn flip_horizontal(&mut self) {
        for row in self.px.chunks_mut(self.w) {
            row.reverse();
        }
    }

    pub fn flip_vertical(&mut self) {
        for y in 0..self.h / 2 {
            let (a, b) = (y * self.w, (self.h - 1 - y) * self.w);
            for x in 0..self.w {
                self.px.swap(a + x, b + x);
            }
        }
    }

    /// Copy one half onto the other, mirrored.
    pub fn mirror(&mut self, source: Side) {
        let (w, h) = (self.w, self.h);
        match source {
            Side::Left | Side::Right => {
                for row in self.px.chunks_mut(w) {
                    for x in 0..w / 2 {
                        if source == Side::Left {
                            row[w - 1 - x] = row[x];
                        } else {
                            row[x] = row[w - 1 - x];
                        }
                    }
                }
            }
            Side::Top | Side::Bottom => {
                for y in 0..h / 2 {
                    let (from, to) = if source == Side::Top { (y, h - 1 - y) } else { (h - 1 - y, y) };
                    self.px.copy_within(from * w..from * w + w, to * w);
                }
            }
        }
    }

    pub fn shift(&mut self, dx: i64, dy: i64, wrap: bool) {
        let old = self.px.to_vec();
        let (w, h) = (self.w as i64, self.h as i64);
        for y in 0..h {
            for x in 0..w {
                let (sx, sy) = (x - dx, y - dy);
                let v = if wrap {
                    old[(sy.rem_euclid(h) * w + sx.rem_euclid(w)) as usize]
                } else if (0..w).contains(&sx) && (0..h).contains(&sy) {
                    old[(sy * w + sx) as usize]
                } else {
                    0
                };
                self.px[(y * w + x) as usize] = v;
            }
        }
    }

    pub fn replace_color(&mut self, old: u8, new: u8) -> usize {
        let mut count = 0;
        for v in self.px.iter_mut().filter(|v| **v == old) {
            *v = new;
            count += 1;
        }
        count
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

/// Paint `idx` into `dst` wherever `src` is transparent but touches an opaque pixel.
pub fn outline(src: &[u8], dst: &mut [u8], w: usize, idx: u8, diagonal: bool) -> usize {
    let h = if w == 0 { 0 } else { src.len() / w };
    let mut offsets = vec![(1, 0), (-1, 0), (0, 1), (0, -1)];
    if diagonal {
        offsets.extend([(1, 1), (1, -1), (-1, 1), (-1, -1)]);
    }
    let at = |x: i64, y: i64| {
        (x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h) && src[y as usize * w + x as usize] != 0
    };
    let mut marks = Vec::new();
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            if src[y as usize * w + x as usize] == 0 && offsets.iter().any(|&(ox, oy)| at(x + ox, y + oy)) {
                marks.push(y as usize * w + x as usize);
            }
        }
    }
    for &i in &marks {
        dst[i] = idx;
    }
    marks.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(c: &Canvas) -> String {
        c.px.chunks(c.w)
            .map(|r| r.iter().map(|&v| if v == 0 { '.' } else { (b'0' + v) as char }).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn line_rect_fill() {
        let mut px = vec![0; 25];
        let mut c = Canvas::new(5, &mut px);
        c.line(0, 0, 4, 2, 1);
        assert_eq!(show(&c), "1....\n.11..\n...11\n.....\n.....");
        c.rect(0, 3, 5, 2, 2, false);
        assert_eq!(c.flood_fill(4, 0, 3, true), Some(6));
        assert_eq!(c.flood_fill(9, 9, 3, true), None);
        assert_eq!(show(&c), "13333\n.1133\n...11\n22222\n22222");
    }

    #[test]
    fn ellipse_mirror_shift() {
        let mut px = vec![0; 36];
        let mut c = Canvas::new(6, &mut px);
        c.ellipse(0, 0, 6, 6, 1, false);
        assert_eq!(show(&c), ".1111.\n1....1\n1....1\n1....1\n1....1\n.1111.");
        c.shift(1, 0, true);
        c.mirror(Side::Left);
        c.flip_vertical();
        assert_eq!(show(&c), "..11..\n11..11\n11..11\n11..11\n11..11\n..11..");
    }

    #[test]
    fn outline_marks_neighbors() {
        let src = vec![0, 0, 0, 0, 1, 0, 0, 0, 0];
        let mut dst = src.clone();
        assert_eq!(outline(&src, &mut dst, 3, 2, false), 4);
        assert_eq!(dst, vec![0, 2, 0, 2, 1, 2, 0, 2, 0]);
    }
}
