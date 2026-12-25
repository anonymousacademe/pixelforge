//! Automatic checks on a generated image, so review starts from a short list of likely problems
//! instead of looking at everything: a background that should be transparent, a subject cut off
//! at the canvas edges, or one drawn much smaller than its canvas (so it looks smaller than the
//! size it was asked for).

use super::Request;
use crate::Sprite;

/// Tag given to generated assets the checks flagged.
pub const FLAG: &str = "needs-fix";

/// What looks wrong with a result (empty: nothing found). Characters and tilesets aren't checked.
pub fn check(s: &Sprite, req: &Request) -> Vec<String> {
    let transparent = match req {
        Request::Image { transparent, .. } => *transparent,
        Request::Animate { .. } => true,
        _ => return Vec::new(),
    };
    if !transparent {
        return Vec::new(); // a scene may fill its canvas
    }
    let (w, h) = (s.width, s.height);
    if w == 0 || h == 0 || s.cels.is_empty() || s.cels[0].is_empty() {
        return Vec::new();
    }
    let px = &s.cels[0][0].pixels;
    let on = |x: usize, y: usize| px[y * w + x] != 0;
    let mut out = Vec::new();
    // Background: a transparent sprite's border is mostly empty, whatever stands on it.
    let border: Vec<bool> = (0..w).flat_map(|x| [on(x, 0), on(x, h - 1)]).chain((0..h).flat_map(|y| [on(0, y), on(w - 1, y)])).collect();
    let filled = border.iter().filter(|b| **b).count() as f64 / border.len() as f64;
    let area = px.iter().filter(|p| **p != 0).count() as f64 / px.len() as f64;
    if filled > 0.4 || area > 0.8 {
        out.push(format!("has a background ({:.0}% of its edge and {:.0}% of the canvas are filled in)", filled * 100.0, area * 100.0));
        return out; // the size checks mean nothing then
    }
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if on(x, y) {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
        }
    }
    if x0 > x1 {
        out.push("is empty".into());
        return out;
    }
    let (bw, bh) = (x1 - x0 + 1, y1 - y0 + 1);
    // A background inset from the canvas edge: a near-solid block almost the size of the canvas.
    let inside = (y0..=y1).flat_map(|y| (x0..=x1).map(move |x| (x, y))).filter(|&(x, y)| on(x, y)).count();
    let solid = inside as f64 / (bw * bh) as f64;
    if bw * 100 >= w * 85 && bh * 100 >= h * 85 && solid > 0.9 {
        out.push(format!("has a background (a solid {bw}×{bh} block, {:.0}% filled in)", solid * 100.0));
        return out;
    }
    if x0 == 0 && x1 == w - 1 && y0 == 0 {
        out.push("touches the left, right and top edges: it may be cut off, or drawn on its own patch of ground".into());
    }
    if (bw as f64) < 0.5 * w as f64 && (bh as f64) < 0.5 * h as f64 {
        out.push(format!("is drawn small ({bw}×{bh} of {w}×{h}): it will look smaller than its size"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate::convert::image_sprite;
    use crate::pixelize::RgbaImage;

    fn req() -> Request {
        Request::Image { prompt: "x".into(), width: 32, height: 32, view: String::new(), outline: String::new(), detail: String::new(), transparent: true, role: None, quality: Default::default(), style_from: vec![], seed: None }
    }

    fn with(f: impl Fn(usize, usize) -> bool) -> Sprite {
        let mut img = RgbaImage::new(32, 32);
        for y in 0..32 {
            for x in 0..32 {
                if f(x, y) {
                    img.put(x, y, [200, 100, 50, 255]);
                }
            }
        }
        image_sprite("t", &img, None)
    }

    #[test]
    fn finds_backgrounds_crops_and_small_subjects() {
        assert!(check(&with(|x, y| (6..26).contains(&x) && (4..32).contains(&y)), &req()).is_empty(), "a normal prop standing on the bottom edge");
        assert!(check(&with(|_, _| true), &req())[0].contains("background"));
        assert!(check(&with(|_, y| y < 30), &req())[0].contains("background"));
        // A background with rounded, empty corners still fills most of the canvas.
        assert!(check(&with(|x, y| (x as i32 - 16).pow(2) + (y as i32 - 16).pow(2) < 19 * 19), &req())[0].contains("background"));
        // A background square with a one-pixel empty margin round it.
        assert!(check(&with(|x, y| (1..31).contains(&x) && (1..31).contains(&y)), &req())[0].contains("background"));
        assert!(check(&with(|x, y| (12..20).contains(&x) && (20..28).contains(&y)), &req())[0].contains("drawn small"));
        // A diamond touching the left, right and top edges, with most of its border still empty.
        let wide = check(&with(|x, y| (x as i32 - 16).abs() + (y as i32 - 8).abs() * 2 <= 16), &req());
        assert!(wide.iter().any(|c| c.contains("cut off")), "{wide:?}");
        let mut opaque = req();
        if let Request::Image { transparent, .. } = &mut opaque {
            *transparent = false;
        }
        assert!(check(&with(|_, _| true), &opaque).is_empty(), "opaque images may fill the canvas");
    }
}
