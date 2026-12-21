//! Pseudo-pixel grid detection: AI "pixel art" from a general model is drawn at ~1024 px with
//! soft, uneven pseudo-pixels. The edge profile's Fourier response at 1/p is high when edges
//! repeat every p px; a confidence gate decides whether to trust it (FINDINGS §5.2, §6 stage 2).

/// Detected (or given) grid, in the coordinates of the image it was measured on.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Grid {
    /// Square cell size in px.
    pub period: f32,
    /// Offset of the first cell edge in x and y (0..period).
    pub phase: (f32, f32),
    /// 0..1; how much of the edge energy the period explains.
    pub confidence: f32,
}

/// Periods a JPEG's 8×8 blocks fake (they fooled the detector at 5.3 px on real images).
const JPEG_PERIODS: [f64; 7] = [8.0 / 3.0, 4.0, 16.0 / 3.0, 8.0, 16.0, 24.0, 32.0];
const LO: f64 = 3.0;
const HI: f64 = 64.0;

/// Mean |gradient| along x for each column gap (`axis_x`), or along y for each row gap.
pub fn edge_profile(gray: &[f32], w: usize, h: usize, axis_x: bool) -> Vec<f64> {
    if axis_x {
        (0..w.saturating_sub(1)).map(|x| (0..h).map(|y| (gray[y * w + x + 1] - gray[y * w + x]).abs() as f64).sum::<f64>() / h as f64).collect()
    } else {
        (0..h.saturating_sub(1)).map(|y| (0..w).map(|x| (gray[(y + 1) * w + x] - gray[y * w + x]).abs() as f64).sum::<f64>() / w as f64).collect()
    }
}

/// The profile minus its 15 px moving average (numpy `convolve(mode="same")`, zero padded), so
/// big shape edges don't win over the pixel grid.
fn high_pass(q: &[f64]) -> Vec<f64> {
    let n = q.len() as isize;
    (0..n)
        .map(|i| {
            let s: f64 = (i - 7..=i + 7).filter(|&j| j >= 0 && j < n).map(|j| q[j as usize]).sum();
            q[i as usize] - s / 15.0
        })
        .collect()
}

/// Σ q[n]·e^(−2πi·n/p), by rotating a phasor.
fn fourier(q: &[f64], p: f64) -> (f64, f64) {
    let (s, c) = (-2.0 * std::f64::consts::PI / p).sin_cos();
    let (mut zr, mut zi) = (1.0f64, 0.0f64);
    let (mut re, mut im) = (0.0, 0.0);
    for &v in q {
        re += v * zr;
        im += v * zi;
        (zr, zi) = (zr * c - zi * s, zr * s + zi * c);
    }
    (re, im)
}

fn phase(q: &[f64], p: f64) -> f64 {
    let (re, im) = fourier(q, p);
    (-im.atan2(re) / (2.0 * std::f64::consts::PI) * p).rem_euclid(p)
}

/// Square-pixel period, phase and confidence from the x and y edge profiles. Harmonics p/2, p/3
/// of the true period score about as high as p, so after the strongest peak we move up to 4×,
/// 3× or 2× of it while that multiple still scores ≥ 70% of the peak.
pub fn detect(px: &[f64], py: &[f64], jpeg: bool) -> Option<Grid> {
    let hi = HI.min(px.len().min(py.len()) as f64 / 12.0); // at least 12 cells across
    if hi <= LO {
        return None;
    }
    let profs = [high_pass(px), high_pass(py)];
    let norms: Vec<f64> = profs.iter().map(|q| q.iter().map(|v| v.abs()).sum::<f64>() + 1e-9).collect();
    let resp = |p: f64| {
        let mut r = profs.iter().zip(&norms).map(|(q, n)| {
            let (re, im) = fourier(q, p);
            re.hypot(im) / n
        });
        let mut r = (r.next().unwrap() + r.next().unwrap()) / 2.0;
        if jpeg && JPEG_PERIODS.iter().any(|m| (p - m).abs() < 0.25) {
            r *= 0.5;
        }
        r
    };
    let periods: Vec<f64> = (0..).map(|k| LO + k as f64 * 0.02).take_while(|&p| p < hi).collect();
    let (mut p, best) = periods.iter().map(|&p| (p, resp(p))).fold((LO, f64::MIN), |b, e| if e.1 > b.1 { e } else { b });
    for m in [4.0, 3.0, 2.0] {
        if p * m >= hi {
            continue;
        }
        let (c, s) = (0..30).map(|k| p * m - 0.3 + k as f64 * 0.02).map(|c| (c, resp(c))).fold((0.0, f64::MIN), |b, e| if e.1 > b.1 { e } else { b });
        if s >= 0.7 * best {
            p = c;
            break;
        }
    }
    Some(Grid { period: p as f32, phase: (phase(&profs[0], p) as f32, phase(&profs[1], p) as f32), confidence: resp(p) as f32 })
}

/// Detect on an RGB(A) work image (alpha composited over mid grey).
pub fn detect_rgba(data: &[u8], w: usize, h: usize, jpeg: bool) -> Option<Grid> {
    let gray: Vec<f32> = data
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| {
            let a = p[3] as f32 / 255.0;
            (p[0] as f32 + p[1] as f32 + p[2] as f32) / 3.0 * a + 128.0 * (1.0 - a)
        })
        .collect();
    detect(&edge_profile(&gray, w, h, true), &edge_profile(&gray, w, h, false), jpeg)
}

/// Where the cells start along one axis: edges sit at phase + k·p (+0.5, because the gradient
/// lies between pixels); the first cell may start before 0.
pub fn origin(phase: f32, period: f32) -> f64 {
    let (ph, p) = (phase as f64, period as f64);
    let x0 = (ph + 0.5).rem_euclid(p);
    if x0 > p / 2.0 { x0 - p } else { x0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Blocks of random grey at a non-integer period, softened at the edges.
    fn fake(period: f64, cells: usize) -> (Vec<f32>, usize) {
        let n = (period * cells as f64) as usize;
        let mut seed = 12345u32;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed % 200) as f32
        };
        let vals: Vec<f32> = (0..cells * cells).map(|_| rnd()).collect();
        let g = (0..n * n).map(|i| vals[((i / n) as f64 / period) as usize * cells + ((i % n) as f64 / period) as usize]).collect();
        (g, n)
    }

    #[test]
    fn finds_a_fractional_period() {
        for period in [5.5, 7.6, 11.3] {
            let (g, n) = fake(period, 24);
            let grid = detect(&edge_profile(&g, n, n, true), &edge_profile(&g, n, n, false), false).unwrap();
            assert!((grid.period as f64 - period).abs() < 0.1, "{period}: {grid:?}");
            assert!(grid.confidence > 0.3);
        }
    }

    #[test]
    fn small_images_have_no_grid() {
        assert!(detect(&[0.0; 20], &[0.0; 20], false).is_none());
    }
}
