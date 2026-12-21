//! Background → subject mask (FINDINGS §6 stage 3). Generators rarely give the flat border the
//! Python version needs: backdrops are off-white, grey, gradients or vignettes. The flood here
//! follows gradients: it steps between similar neighbours while staying near the border colour,
//! and stops at the subject's edge, which is a jump.

use super::oklab::{self, Lab};
use super::pil;
use super::raster::Plane;

/// OKLab step between neighbours the flood may take.
pub const STEP: f32 = 0.012;
/// How far from the border's median colour the flood may wander.
pub const FAR: f32 = 0.10;

fn median(mut v: Vec<f32>) -> f32 {
    v.sort_by(f32::total_cmp);
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
}

/// Subject mask (255 = keep): flood from every border pixel through neighbours within `step` of
/// the pixel they were reached from and within `far` of the border median.
pub fn gradient_flood(lab: &[Lab], w: usize, h: usize, step: f32, far: f32) -> Plane {
    let border: Vec<usize> = (0..h).flat_map(|y| [y * w, y * w + w - 1]).chain((0..w).flat_map(|x| [x, (h - 1) * w + x])).collect();
    let med: Lab = std::array::from_fn(|c| median(border.iter().map(|&i| lab[i][c]).collect()));
    let (far2, step2) = (far * far, step * step);
    let near = |i: usize| oklab::dist2(lab[i], med) < far2;
    let mut bg = vec![false; w * h];
    let mut stack = Vec::new();
    for &i in &border {
        if !bg[i] && near(i) {
            bg[i] = true;
            stack.push(i);
        }
    }
    while let Some(i) = stack.pop() {
        let (x, y) = (i % w, i / w);
        let mut visit = |j: usize| {
            if !bg[j] && near(j) && oklab::dist2(lab[j], lab[i]) < step2 {
                bg[j] = true;
                stack.push(j);
            }
        };
        if x > 0 {
            visit(i - 1);
        }
        if x + 1 < w {
            visit(i + 1);
        }
        if y > 0 {
            visit(i - w);
        }
        if y + 1 < h {
            visit(i + w);
        }
    }
    Plane { w, h, v: bg.iter().map(|&b| if b { 0 } else { 255 }).collect() }
}

/// Chroma key: everything within `tol` (OKLab distance) of `key` is background.
pub fn key(lab: &[Lab], w: usize, h: usize, key: Lab, tol: f32) -> Plane {
    Plane { w, h, v: lab.iter().map(|&c| if oklab::dist2(c, key) < tol * tol { 0 } else { 255 }).collect() }
}

/// Open (3×3) to drop specks and ragged fringe, then optionally erode 1 px so anti-aliased
/// edges blended with the backdrop don't survive as a halo.
pub fn tidy(mask: &Plane, erode: bool) -> Plane {
    let opened = pil::max_filter(&pil::min_filter(mask, 3), 3);
    if erode { pil::min_filter(&opened, 3) } else { opened }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_a_gradient_backdrop() {
        let (w, h) = (60, 40);
        let mut lab = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let inside = (x as i32 - 30).pow(2) + (y as i32 - 20).pow(2) < 100;
                let c = if inside { [200, 60, 40] } else { [100 + x as u8 / 2, 100 + x as u8 / 2, 130 + y as u8 / 2] };
                lab.push(oklab::from_rgb(c));
            }
        }
        let m = gradient_flood(&lab, w, h, STEP, FAR);
        assert_eq!(m.at(0, 0), 0);
        assert_eq!(m.at(59, 39), 0);
        assert_eq!(m.at(30, 20), 255);
        let kept = m.v.iter().filter(|&&v| v == 255).count();
        assert!((280..=330).contains(&kept), "{kept}");
    }
}
