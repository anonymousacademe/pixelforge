//! The palette stage (FINDINGS §6 stage 6), all in OKLab: contrast lift, k-means for the image's
//! own colours, ramp mapping for textures, and dithering on request.

use super::oklab::{self, Lab};

/// Gentle lift before snapping to a locked palette: lightness contrast up to `cap` around the
/// mean, chroma ×1.15. Keeps hue, unlike per-channel RGB autocontrast (which tinted grey
/// backdrops cyan and pink in the experiments).
pub fn lift(cells: &mut [Lab], cap: f32) {
    if cap <= 0.0 || cells.is_empty() {
        return;
    }
    let mut l: Vec<f32> = cells.iter().map(|c| c[0]).collect();
    l.sort_by(f32::total_cmp);
    let (lo, hi) = (quantile(&l, 0.02), quantile(&l, 0.98));
    let gain = cap.min(0.8 / (hi - lo).max(1e-3));
    let mu = l.iter().sum::<f32>() / l.len() as f32;
    for c in cells {
        c[0] = (mu + (c[0] - mu) * gain).clamp(0.0, 1.0);
        c[1] *= 1.15;
        c[2] *= 1.15;
    }
}

/// numpy's default (linear) quantile of sorted values.
pub fn quantile(sorted: &[f32], q: f32) -> f32 {
    let pos = q * (sorted.len() - 1) as f32;
    let (i, f) = (pos.floor() as usize, pos.fract());
    if i + 1 < sorted.len() { sorted[i] + (sorted[i + 1] - sorted[i]) * f } else { sorted[i] }
}

/// xorshift: deterministic, so the same image always gives the same palette.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// k-means++ in OKLab. Returns up to `k` centroids, each replaced by its nearest member so the
/// palette holds real source colours.
pub fn kmeans(points: &[Lab], k: usize, iters: usize) -> Vec<Lab> {
    let mut uniq: Vec<Lab> = points.to_vec();
    uniq.sort_by(|a, b| a.partial_cmp(b).unwrap());
    uniq.dedup();
    if uniq.len() <= k {
        return uniq;
    }
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut cent = vec![points[(rng.next() * points.len() as f64) as usize]];
    let mut d: Vec<f32> = points.iter().map(|p| oklab::dist2(*p, cent[0])).collect();
    while cent.len() < k {
        let total: f64 = d.iter().map(|&v| v as f64).sum();
        if total <= 0.0 {
            break;
        }
        let mut r = rng.next() * total;
        let mut pick = points.len() - 1;
        for (i, &v) in d.iter().enumerate() {
            r -= v as f64;
            if r <= 0.0 && v > 0.0 {
                pick = i;
                break;
            }
        }
        cent.push(points[pick]);
        for (dv, p) in d.iter_mut().zip(points) {
            *dv = dv.min(oklab::dist2(*p, points[pick]));
        }
    }
    let mut label = vec![0usize; points.len()];
    for _ in 0..iters {
        let mut changed = false;
        for (l, p) in label.iter_mut().zip(points) {
            let n = oklab::nearest(*p, &cent);
            changed |= n != *l;
            *l = n;
        }
        let mut sum = vec![[0f64; 3]; cent.len()];
        let mut cnt = vec![0usize; cent.len()];
        for (&l, p) in label.iter().zip(points) {
            (0..3).for_each(|c| sum[l][c] += p[c] as f64);
            cnt[l] += 1;
        }
        for (j, c) in cent.iter_mut().enumerate() {
            if cnt[j] > 0 {
                *c = std::array::from_fn(|i| (sum[j][i] / cnt[j] as f64) as f32);
            }
        }
        if !changed {
            break;
        }
    }
    let mut out: Vec<Lab> = Vec::new();
    for (j, c) in cent.iter().enumerate() {
        let members = points.iter().zip(&label).filter(|(_, l)| **l == j).map(|(p, _)| *p);
        if let Some(m) = members.min_by(|a, b| oklab::dist2(*a, *c).total_cmp(&oklab::dist2(*b, *c)))
            && !out.contains(&m)
        {
            out.push(m);
        }
    }
    out
}

/// A dark → light run of palette colours for one material, with the share of pixels per step.
#[derive(Clone, Debug, PartialEq)]
pub struct RampLab {
    pub colors: Vec<Lab>,
    pub weights: Vec<f32>,
}

/// Ramp mapping (FINDINGS §5.4): each cell goes to the ramp whose mid tone is nearest in hue and
/// chroma (OKLab a, b), then its lightness rank within that ramp's cells picks the step. Hue
/// comes from the ramp, the pattern from the source. Returns (ramp, step) per cell.
pub fn ramp_map(cells: &[Lab], ramps: &[RampLab]) -> Vec<(usize, usize)> {
    let mids: Vec<Lab> = ramps.iter().map(|r| r.colors[r.colors.len() / 2]).collect();
    let pick = |c: &Lab| {
        let ab = |m: &Lab| (c[1] - m[1]).powi(2) + (c[2] - m[2]).powi(2);
        (0..mids.len()).min_by(|&a, &b| ab(&mids[a]).total_cmp(&ab(&mids[b]))).unwrap_or(0)
    };
    let which: Vec<usize> = cells.iter().map(pick).collect();
    let mut out = vec![(0, 0); cells.len()];
    for (r, ramp) in ramps.iter().enumerate() {
        let mut l: Vec<f32> = cells.iter().zip(&which).filter(|(_, w)| **w == r).map(|(c, _)| c[0]).collect();
        if l.is_empty() {
            continue;
        }
        l.sort_by(f32::total_cmp);
        let n = ramp.colors.len();
        let w: Vec<f32> = if ramp.weights.len() == n { ramp.weights.clone() } else { vec![1.0; n] };
        let total: f32 = w.iter().sum();
        let mut acc = 0.0;
        let cuts: Vec<f32> = w[..n - 1]
            .iter()
            .map(|v| {
                acc += v / total;
                quantile(&l, acc)
            })
            .collect();
        for (i, c) in cells.iter().enumerate() {
            if which[i] == r {
                out[i] = (r, cuts.iter().filter(|&&cut| cut < c[0]).count());
            }
        }
    }
    out
}

/// Floyd–Steinberg in OKLab on a rows×cols grid (None = transparent, filled with the mean so
/// error doesn't pool there). Edges are padded by replication and cropped back afterwards:
/// unpadded, error pools along the border and shows up as stray edge pixels (Python `_dithered`).
pub fn floyd_steinberg(cells: &[Vec<Option<Lab>>], palette: &[Lab]) -> Vec<Vec<usize>> {
    const PAD: usize = 3;
    let rows = cells.len();
    let cols = cells[0].len();
    let opaque: Vec<Lab> = cells.iter().flatten().flatten().copied().collect();
    let fill: Lab = if opaque.is_empty() { [0.0; 3] } else { std::array::from_fn(|i| opaque.iter().map(|c| c[i]).sum::<f32>() / opaque.len() as f32) };
    let (w, h) = (cols + 2 * PAD, rows + 2 * PAD);
    let mut buf: Vec<Lab> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x.clamp(PAD, PAD + cols - 1) - PAD, y.clamp(PAD, PAD + rows - 1) - PAD)))
        .map(|(x, y)| cells[y][x].unwrap_or(fill))
        .collect();
    let mut idx = vec![0usize; w * h];
    for y in 0..h {
        for x in 0..w {
            let old = buf[y * w + x];
            let i = oklab::nearest(old, palette);
            idx[y * w + x] = i;
            let err: Lab = std::array::from_fn(|c| old[c] - palette[i][c]);
            let mut spread = |dx: isize, dy: usize, f: f32| {
                let (nx, ny) = (x as isize + dx, y + dy);
                if nx >= 0 && (nx as usize) < w && ny < h {
                    let p = &mut buf[ny * w + nx as usize];
                    (0..3).for_each(|c| p[c] += err[c] * f);
                }
            };
            spread(1, 0, 7.0 / 16.0);
            spread(-1, 1, 3.0 / 16.0);
            spread(0, 1, 5.0 / 16.0);
            spread(1, 1, 1.0 / 16.0);
        }
    }
    (0..rows).map(|y| (0..cols).map(|x| idx[(y + PAD) * w + x + PAD]).collect()).collect()
}

/// 2×2 ordered (Bayer) dither: a small lightness offset per position before snapping.
pub fn ordered2x2(cells: &[Vec<Option<Lab>>], palette: &[Lab]) -> Vec<Vec<usize>> {
    const BAYER: [[f32; 2]; 2] = [[0.0, 2.0], [3.0, 1.0]];
    cells
        .iter()
        .enumerate()
        .map(|(y, row)| {
            row.iter()
                .enumerate()
                .map(|(x, c)| {
                    let mut c = c.unwrap_or([0.0; 3]);
                    c[0] += (BAYER[y % 2][x % 2] / 4.0 - 0.375) * 0.06;
                    oklab::nearest(c, palette)
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kmeans_keeps_few_colours_and_picks_members() {
        let pts: Vec<Lab> = [[0, 0, 0], [255, 255, 255], [200, 30, 30]].iter().map(|&c| oklab::from_rgb(c)).collect();
        assert_eq!(kmeans(&pts, 8, 10).len(), 3);
        let many: Vec<Lab> = (0..200u32).map(|i| oklab::from_rgb([(i % 2 * 200) as u8, (i % 7) as u8, 40])).collect();
        let k = kmeans(&many, 2, 20);
        assert_eq!(k.len(), 2);
        assert!(k.iter().all(|c| many.contains(c)));
    }

    #[test]
    fn ramp_steps_follow_lightness_quantiles() {
        let ramp = RampLab { colors: vec![[0.3, 0.0, 0.1], [0.5, 0.0, 0.1], [0.7, 0.0, 0.1]], weights: vec![1.0, 1.0, 1.0] };
        let cells: Vec<Lab> = (0..9).map(|i| [0.1 * i as f32, 0.0, 0.1]).collect();
        let m = ramp_map(&cells, &[ramp]);
        let steps: Vec<usize> = m.iter().map(|s| s.1).collect();
        assert_eq!(steps, vec![0, 0, 0, 1, 1, 1, 2, 2, 2]);
    }

    #[test]
    fn floyd_steinberg_mixes_two_colours_for_grey() {
        let grey = oklab::from_rgb([128, 128, 128]);
        let cells = vec![vec![Some(grey); 8]; 8];
        let pal = [oklab::from_rgb([0, 0, 0]), oklab::from_rgb([255, 255, 255])];
        let idx = floyd_steinberg(&cells, &pal);
        let white = idx.iter().flatten().filter(|&&i| i == 1).count();
        assert!((16..=48).contains(&white), "{white}");
    }
}
