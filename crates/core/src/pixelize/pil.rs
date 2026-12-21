//! Pillow operations the Python sketch mode relies on, ported integer for integer from
//! libImaging (Pillow 13) so sketch-mode results match the Python version exactly: box resize,
//! rank filters, autocontrast, "L" and HSV conversions, mask paste and median-cut quantize.

use std::collections::HashMap;

use super::raster::{Plane, Rgb, RgbImage};

const PRECISION_BITS: u32 = 32 - 8 - 2;

/// `(index range start, coefficients)` per output pixel, from Resample.c `precompute_coeffs`
/// with the BOX filter, normalized to fixed point as in `normalize_coeffs_8bpc`.
fn box_coeffs(in_size: usize, out_size: usize) -> Vec<(usize, Vec<i32>)> {
    let scale = in_size as f32 as f64 / out_size as f64;
    let filterscale = scale.max(1.0);
    let support = 0.5 * filterscale;
    let inv = 1.0 / filterscale;
    (0..out_size)
        .map(|xx| {
            let center = (xx as f64 + 0.5) * scale;
            let xmin = ((center - support + 0.5) as i64).max(0) as usize;
            let xmax = ((center + support + 0.5) as i64).min(in_size as i64) as usize;
            let n = xmax.saturating_sub(xmin);
            let mut k: Vec<f64> = (0..n)
                .map(|x| {
                    let v = (x as f64 + xmin as f64 - center + 0.5) * inv;
                    if v > -0.5 && v <= 0.5 { 1.0 } else { 0.0 }
                })
                .collect();
            let ww: f64 = k.iter().sum();
            if ww != 0.0 {
                k.iter_mut().for_each(|v| *v /= ww);
            }
            let kk = k
                .iter()
                .map(|&v| {
                    let f = v * (1u32 << PRECISION_BITS) as f64;
                    if v < 0.0 { (-0.5 + f) as i32 } else { (0.5 + f) as i32 }
                })
                .collect();
            (xmin, kk)
        })
        .collect()
}

fn clip8(ss: i32) -> u8 {
    (ss >> PRECISION_BITS).clamp(0, 255) as u8
}

fn resample_h(p: &Plane, w: usize) -> Plane {
    let co = box_coeffs(p.w, w);
    let mut out = Plane::new(w, p.h, 0);
    for y in 0..p.h {
        for (xx, (xmin, k)) in co.iter().enumerate() {
            let mut ss: i32 = 1 << (PRECISION_BITS - 1);
            for (x, &kv) in k.iter().enumerate() {
                ss += p.at(x + xmin, y) as i32 * kv;
            }
            out.v[y * w + xx] = clip8(ss);
        }
    }
    out
}

fn resample_v(p: &Plane, h: usize) -> Plane {
    let co = box_coeffs(p.h, h);
    let mut out = Plane::new(p.w, h, 0);
    for (yy, (ymin, k)) in co.iter().enumerate() {
        for x in 0..p.w {
            let mut ss: i32 = 1 << (PRECISION_BITS - 1);
            for (y, &kv) in k.iter().enumerate() {
                ss += p.at(x, y + ymin) as i32 * kv;
            }
            out.v[yy * p.w + x] = clip8(ss);
        }
    }
    out
}

/// `Image.resize(size, Image.BOX)` on one 8-bit plane.
pub fn resize_box(p: &Plane, w: usize, h: usize) -> Plane {
    let (need_h, need_v) = (w != p.w, h != p.h);
    let dy = p.h as i64 - h as i64;
    let horizontal_first = !(dy > 0 && dy > (p.w as i64 - w as i64) * 2);
    let mut out = p.clone();
    if horizontal_first {
        if need_h {
            out = resample_h(&out, w);
        }
        if need_v {
            out = resample_v(&out, h);
        }
    } else {
        if need_v {
            out = resample_v(&out, h);
        }
        if need_h {
            out = resample_h(&out, w);
        }
    }
    out
}

/// `Image.resize(size, Image.NEAREST)`: the source pixel under each target pixel's centre.
pub fn resize_nearest(p: &Plane, w: usize, h: usize) -> Plane {
    let (sx, sy) = (p.w as f64 / w as f64, p.h as f64 / h as f64);
    let mut out = Plane::new(w, h, 0);
    for y in 0..h {
        let yy = (((y as f64 + 0.5) * sy) as usize).min(p.h - 1);
        for x in 0..w {
            let xx = (((x as f64 + 0.5) * sx) as usize).min(p.w - 1);
            out.v[y * w + x] = p.at(xx, yy);
        }
    }
    out
}

/// `ImageFilter.RankFilter(size, rank)`: edges replicated, then the rank-th smallest value of
/// each size×size window. Min = rank 0, max = size²−1, median = size²/2.
pub fn rank_filter(p: &Plane, size: usize, rank: usize) -> Plane {
    let m = size / 2;
    let at = |x: isize, y: isize| p.at(x.clamp(0, p.w as isize - 1) as usize, y.clamp(0, p.h as isize - 1) as usize);
    let mut out = Plane::new(p.w, p.h, 0);
    let mut buf = Vec::with_capacity(size * size);
    for y in 0..p.h as isize {
        for x in 0..p.w as isize {
            buf.clear();
            for j in -(m as isize)..=m as isize {
                for i in -(m as isize)..=m as isize {
                    buf.push(at(x + i, y + j));
                }
            }
            out.v[y as usize * p.w + x as usize] = *buf.select_nth_unstable(rank).1;
        }
    }
    out
}

/// Max filter over a square window, as a separable pass (same result as the rank filter with
/// rank size²−1, much faster for the big windows sketch mode uses on ink).
pub fn max_filter(p: &Plane, size: usize) -> Plane {
    let m = (size / 2) as isize;
    let pass = |src: &Plane, horiz: bool| -> Plane {
        let mut out = Plane::new(src.w, src.h, 0);
        for y in 0..src.h as isize {
            for x in 0..src.w as isize {
                let mut best = 0u8;
                for d in -m..=m {
                    let (xx, yy) = if horiz { (x + d, y) } else { (x, y + d) };
                    let v = src.at(xx.clamp(0, src.w as isize - 1) as usize, yy.clamp(0, src.h as isize - 1) as usize);
                    best = best.max(v);
                }
                out.v[y as usize * src.w + x as usize] = best;
            }
        }
        out
    };
    pass(&pass(p, true), false)
}

/// Min filter, separable (rank 0).
pub fn min_filter(p: &Plane, size: usize) -> Plane {
    max_filter(&p.map(|v| 255 - v), size).map(|v| 255 - v)
}

/// `ImageOps.autocontrast(image, cutoff)` for an RGB image (one lookup table per band).
pub fn autocontrast(img: &RgbImage, cutoff: u32) -> RgbImage {
    let mut luts = [[0u8; 256]; 3];
    for (c, lut) in luts.iter_mut().enumerate() {
        let mut h = [0i64; 256];
        for p in &img.px {
            h[p[c] as usize] += 1;
        }
        if cutoff > 0 {
            let n: i64 = h.iter().sum();
            // Remove cutoff% of the pixels from each end of the histogram.
            let cut_end = |bins: &mut dyn Iterator<Item = &mut i64>| {
                let mut cut = n * cutoff as i64 / 100;
                for b in bins {
                    if cut > *b {
                        cut -= *b;
                        *b = 0;
                    } else {
                        *b -= cut;
                        cut = 0;
                    }
                    if cut <= 0 {
                        break;
                    }
                }
            };
            cut_end(&mut h.iter_mut());
            cut_end(&mut h.iter_mut().rev());
        }
        let lo = (0..256).find(|&i| h[i] != 0).unwrap_or(255);
        let hi = (0..256).rev().find(|&i| h[i] != 0).unwrap_or(0);
        for (ix, v) in lut.iter_mut().enumerate() {
            *v = if hi <= lo {
                ix as u8
            } else {
                let scale = 255.0 / (hi - lo) as f64;
                let offset = -(lo as f64) * scale;
                ((ix as f64 * scale + offset) as i64).clamp(0, 255) as u8
            };
        }
    }
    RgbImage { w: img.w, h: img.h, px: img.px.iter().map(|p| [luts[0][p[0] as usize], luts[1][p[1] as usize], luts[2][p[2] as usize]]).collect() }
}

/// `convert("L")`: ITU-R 601 luma in 16-bit fixed point.
pub fn luma8(c: Rgb) -> u8 {
    ((c[0] as u32 * 19595 + c[1] as u32 * 38470 + c[2] as u32 * 7471 + 0x8000) >> 16) as u8
}

/// The S band of `convert("HSV")`.
pub fn hsv_sat(c: Rgb) -> u8 {
    let maxc = c[0].max(c[1]).max(c[2]);
    let minc = c[0].min(c[1]).min(c[2]);
    if maxc == minc {
        return 0;
    }
    let s = (maxc - minc) as f32 / maxc as f32;
    ((s as f64 * 255.0) as i32).clamp(0, 255) as u8
}

/// `DIV255(in1 * (255 - mask) + in2 * mask)`, Pillow's paste-with-mask blend.
pub fn blend(dst: u8, src: u8, mask: u8) -> u8 {
    let t = dst as u32 * (255 - mask as u32) + src as u32 * mask as u32 + 128;
    (((t >> 8) + t) >> 8) as u8
}

// --- median cut (Quant.c) ------------------------------------------------------------------

struct Entry {
    c: Rgb,
    count: u32,
}

struct BoxNode {
    entries: Vec<usize>,
    pixel_count: u32,
    children: Option<(usize, usize)>,
}

/// Quant.c's binary heap (1-based, max on pixel count), kept exact because the order it pops
/// equal-count boxes decides which box is split next.
struct Heap {
    v: Vec<usize>,
}

impl Heap {
    fn add(&mut self, nodes: &[BoxNode], val: usize) {
        let cmp = |a: usize, b: usize| nodes[a].pixel_count as i64 - nodes[b].pixel_count as i64;
        self.v.push(val);
        let mut k = self.v.len() - 1;
        while k != 1 {
            if cmp(val, self.v[k / 2]) <= 0 {
                break;
            }
            self.v[k] = self.v[k / 2];
            k >>= 1;
        }
        self.v[k] = val;
    }

    fn remove(&mut self, nodes: &[BoxNode]) -> Option<usize> {
        let cmp = |a: usize, b: usize| nodes[a].pixel_count as i64 - nodes[b].pixel_count as i64;
        if self.v.len() <= 1 {
            return None;
        }
        let r = self.v[1];
        let v = self.v.pop().unwrap();
        let count = self.v.len() - 1;
        if count == 0 {
            return Some(r);
        }
        let mut k = 1;
        while k * 2 <= count {
            let mut l = k * 2;
            if l < count && cmp(self.v[l], self.v[l + 1]) < 0 {
                l += 1;
            }
            if cmp(v, self.v[l]) > 0 {
                break;
            }
            self.v[k] = self.v[l];
            k = l;
        }
        self.v[k] = v;
        Some(r)
    }
}

fn dist2(a: Rgb, b: Rgb) -> u32 {
    (0..3).map(|i| (a[i] as i32 - b[i] as i32).pow(2) as u32).sum()
}

/// `Image.quantize(colors, method=MEDIANCUT)` on RGB pixels: the palette, and each pixel's index.
pub fn quantize_mediancut(pixels: &[Rgb], colors: usize) -> (Vec<Rgb>, Vec<u32>) {
    // 1. Count colours; past 65536 distinct ones Pillow drops low bits until they fit.
    let mut scale = 0u32;
    let (entries, lookup) = loop {
        let mut index: HashMap<Rgb, usize> = HashMap::new();
        let mut entries: Vec<Entry> = Vec::new();
        for p in pixels {
            let k = [p[0] >> scale, p[1] >> scale, p[2] >> scale];
            let i = *index.entry(k).or_insert_with(|| {
                entries.push(Entry { c: k, count: 0 });
                entries.len() - 1
            });
            entries[i].count += 1;
        }
        if entries.len() <= 65536 {
            break (entries, index);
        }
        scale += 1;
    };
    // 2-3. Median cut.
    let mut nodes = vec![BoxNode { entries: (0..entries.len()).collect(), pixel_count: pixels.len() as u32, children: None }];
    let mut heap = Heap { v: vec![0] };
    heap.add(&nodes, 0);
    let volume = |n: &BoxNode| -> i64 {
        (0..3)
            .map(|a| {
                let vals = n.entries.iter().map(|&e| entries[e].c[a] as i64);
                vals.clone().max().unwrap_or(0) - vals.min().unwrap_or(0) + 1
            })
            .product()
    };
    'cut: for _ in 1..colors {
        let node = loop {
            match heap.remove(&nodes) {
                None => break 'cut,
                Some(n) if volume(&nodes[n]) == 1 => continue,
                Some(n) => break n,
            }
        };
        let (l, r) = split(&nodes[node], &entries);
        let li = nodes.len();
        nodes.push(l);
        nodes.push(r);
        nodes[node].children = Some((li, li + 1));
        heap.add(&nodes, li);
        heap.add(&nodes, li + 1);
    }
    // 4. Number the leaf boxes, left first.
    let mut box_of = vec![0u32; entries.len()];
    let mut n_boxes = 0u32;
    let mut stack = vec![0usize];
    while let Some(n) = stack.pop() {
        match nodes[n].children {
            Some((l, r)) => {
                stack.push(r);
                stack.push(l);
            }
            None if !nodes[n].entries.is_empty() => {
                for &e in &nodes[n].entries {
                    box_of[e] = n_boxes;
                }
                n_boxes += 1;
            }
            None => {}
        }
    }
    let n_boxes = n_boxes as usize;
    // 5-6. Palette = mean of each box's pixels.
    let key = |p: &Rgb| [p[0] >> scale, p[1] >> scale, p[2] >> scale];
    let pix_box: Vec<usize> = pixels.iter().map(|p| box_of[lookup[&key(p)]] as usize).collect();
    let mut sum = vec![[0u64; 3]; n_boxes];
    let mut cnt = vec![0u64; n_boxes];
    for (p, &b) in pixels.iter().zip(&pix_box) {
        for c in 0..3 {
            sum[b][c] += p[c] as u64;
        }
        cnt[b] += 1;
    }
    let pal: Vec<Rgb> = (0..n_boxes).map(|b| std::array::from_fn(|c| (0.5 + sum[b][c] as f64 / cnt[b] as f64) as u8)).collect();
    // 7. Map each pixel to the nearest palette entry, searching from its own box's entry.
    let mut sorted: Vec<Vec<(u32, usize)>> = Vec::with_capacity(n_boxes);
    for i in 0..n_boxes {
        let mut row: Vec<(u32, usize)> = (0..n_boxes).map(|j| (dist2(pal[i], pal[j]), j)).collect();
        row.sort();
        sorted.push(row);
    }
    let mut cache: HashMap<Rgb, u32> = HashMap::new();
    let idx = pixels
        .iter()
        .zip(&pix_box)
        .map(|(p, &b)| {
            *cache.entry(*p).or_insert_with(|| {
                let mut best = dist2(pal[b], *p);
                let mut bm = b;
                let initial = best << 2;
                for &(d, j) in &sorted[b] {
                    if d > initial {
                        break;
                    }
                    let dd = dist2(pal[j], *p);
                    if dd < best {
                        best = dd;
                        bm = j;
                    }
                }
                bm as u32
            })
        })
        .collect();
    (pal, idx)
}

/// Quant.c `split` + `splitlists`: cut along the axis of largest weighted range, at the median
/// pixel, keeping every entry with the median's value on the left.
fn split(node: &BoxNode, entries: &[Entry]) -> (BoxNode, BoxNode) {
    let range = |a: usize| {
        let vals = node.entries.iter().map(|&e| entries[e].c[a] as i32);
        vals.clone().max().unwrap() - vals.min().unwrap()
    };
    let f = [range(0) * 77, range(1) * 150, range(2) * 29];
    let mut axis = 0;
    for i in 1..3 {
        if f[axis] < f[i] {
            axis = i;
        }
    }
    let mut order = node.entries.clone();
    order.sort_by(|&a, &b| entries[b].c[axis].cmp(&entries[a].c[axis]));
    let val = |i: usize| entries[order[i]].c[axis];
    let mut left = 0u64;
    let mut cut = 0;
    while cut < order.len() {
        left += entries[order[cut]].count as u64;
        cut += 1;
        if left * 2 > node.pixel_count as u64 {
            break;
        }
    }
    if cut < order.len() {
        let v = val(cut - 1);
        while cut < order.len() && val(cut) == v {
            cut += 1;
        }
    }
    if cut == order.len() {
        let v = val(order.len() - 1);
        while cut > 0 && val(cut - 1) == v {
            cut -= 1;
        }
    }
    let count = |es: &[usize]| es.iter().map(|&e| entries[e].count).sum();
    let (l, r) = (order[..cut].to_vec(), order[cut..].to_vec());
    (
        BoxNode { pixel_count: count(&l), entries: l, children: None },
        BoxNode { pixel_count: count(&r), entries: r, children: None },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn few_colours_come_back_exactly() {
        let px: Vec<Rgb> = [[10, 20, 30], [200, 10, 10], [10, 20, 30], [0, 255, 0]].repeat(5);
        let (pal, idx) = quantize_mediancut(&px, 16);
        assert_eq!(pal.len(), 3);
        for (p, i) in px.iter().zip(&idx) {
            assert_eq!(pal[*i as usize], *p);
        }
    }

    #[test]
    fn box_resize_halves_by_averaging() {
        let p = Plane { w: 4, h: 2, v: vec![0, 255, 100, 100, 0, 255, 100, 100] };
        let r = resize_box(&p, 2, 1);
        assert_eq!(r.v, vec![128, 100]);
    }

    #[test]
    fn separable_max_matches_rank() {
        let p = Plane { w: 9, h: 7, v: (0..63).map(|i| ((i * 37) % 251) as u8).collect() };
        assert_eq!(max_filter(&p, 5), rank_filter(&p, 5, 24));
        assert_eq!(min_filter(&p, 3), rank_filter(&p, 3, 0));
    }
}
