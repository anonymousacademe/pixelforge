//! Palette helpers: hue-shifted shading ramps, nearest-color mapping, the shared project palette file.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::color::parse_hex;
use crate::{Error, Result, pyfmt};

/// Shadows drift toward blue-violet.
pub const COOL_HUE: f64 = 250.0;
/// Highlights drift toward yellow.
pub const WARM_HUE: f64 = 55.0;

/// Python's `float % float` for a positive divisor.
fn modf(a: f64, b: f64) -> f64 {
    a.rem_euclid(b)
}

/// `colorsys.rgb_to_hls`.
pub fn rgb_to_hls(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let maxc = r.max(g).max(b);
    let minc = r.min(g).min(b);
    let sumc = maxc + minc;
    let rangec = maxc - minc;
    let l = sumc / 2.0;
    if minc == maxc {
        return (0.0, l, 0.0);
    }
    let s = if l <= 0.5 { rangec / sumc } else { rangec / (2.0 - maxc - minc) };
    let rc = (maxc - r) / rangec;
    let gc = (maxc - g) / rangec;
    let bc = (maxc - b) / rangec;
    let h = if r == maxc {
        bc - gc
    } else if g == maxc {
        2.0 + rc - bc
    } else {
        4.0 + gc - rc
    };
    (modf(h / 6.0, 1.0), l, s)
}

fn hls_v(m1: f64, m2: f64, hue: f64) -> f64 {
    let hue = modf(hue, 1.0);
    if hue < 1.0 / 6.0 {
        m1 + (m2 - m1) * hue * 6.0
    } else if hue < 0.5 {
        m2
    } else if hue < 2.0 / 3.0 {
        m1 + (m2 - m1) * (2.0 / 3.0 - hue) * 6.0
    } else {
        m1
    }
}

/// `colorsys.hls_to_rgb`.
pub fn hls_to_rgb(h: f64, l: f64, s: f64) -> (f64, f64, f64) {
    if s == 0.0 {
        return (l, l, l);
    }
    let m2 = if l <= 0.5 { l * (1.0 + s) } else { l + s - (l * s) };
    let m1 = 2.0 * l - m2;
    (hls_v(m1, m2, h + 1.0 / 3.0), hls_v(m1, m2, h), hls_v(m1, m2, h - 1.0 / 3.0))
}

/// Rotate hue `h` (degrees) toward `target` by up to `amount` degrees along the short way.
fn toward(h: f64, target: f64, amount: f64) -> f64 {
    let diff = modf(target - h + 540.0, 360.0) - 180.0;
    let step = (-amount.abs()).max(amount.abs().min(diff));
    modf(h + step, 360.0)
}

/// A shading ramp, dark to light, with `base` in the middle. Shadows shift hue toward cool and
/// gain a little saturation; highlights shift toward warm and desaturate.
pub fn ramp(base: &str, steps: usize, hue_shift: f64, spread: f64) -> Result<Vec<String>> {
    if !(2..=12).contains(&steps) {
        return Err(Error::Invalid("steps must be 2..12".into()));
    }
    let [r, g, b, _] = parse_hex(base)?;
    let (h, l, s) = rgb_to_hls(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    let h = h * 360.0;
    let mid = (steps as f64 - 1.0) / 2.0;
    let mut out = Vec::with_capacity(steps);
    for i in 0..steps {
        let t = if mid != 0.0 { (i as f64 - mid) / mid } else { 0.0 };
        let (hh, ss) = if t < 0.0 {
            (toward(h, COOL_HUE, hue_shift * -t), (s * (1.0 + 0.15 * -t)).min(1.0))
        } else {
            (toward(h, WARM_HUE, hue_shift * t), s * (1.0 - 0.35 * t))
        };
        let ll = (l + spread * t).clamp(0.05, 0.95);
        let (rr, gg, bb) = hls_to_rgb(hh / 360.0, ll, ss);
        let q = |v: f64| (v * 255.0).round_ties_even() as i64;
        out.push(format!("#{:02x}{:02x}{:02x}", q(rr), q(gg), q(bb)));
    }
    Ok(out)
}

/// [`ramp`] with the default arguments (5 steps, 20 degree hue shift, 0.32 spread).
pub fn ramp_default(base: &str) -> Result<Vec<String>> {
    ramp(base, 5, 20.0, 0.32)
}

/// Index into `palette` of the perceptually nearest color (weighted RGB); the first on ties.
pub fn nearest(color: &str, palette: &[String]) -> Result<usize> {
    let [r, g, b, _] = parse_hex(color)?;
    let (r, g, b) = (r as f64, g as f64, b as f64);
    let mut best: Option<(usize, f64)> = None;
    for (i, c) in palette.iter().enumerate() {
        let [r2, g2, b2, _] = parse_hex(c)?;
        let (r2, g2, b2) = (r2 as f64, g2 as f64, b2 as f64);
        let rm = (r + r2) / 2.0;
        let d = (2.0 + rm / 256.0) * (r - r2).powi(2) + 4.0 * (g - g2).powi(2) + (2.0 + (255.0 - rm) / 256.0) * (b - b2).powi(2);
        if best.is_none_or(|(_, bd)| d < bd) {
            best = Some((i, d));
        }
    }
    best.map(|(i, _)| i).ok_or_else(|| Error::Invalid("palette is empty".into()))
}

/// `<workspace>/.pixelforge/project.json`.
pub fn project_path(workspace: &Path) -> PathBuf {
    workspace.join(".pixelforge").join("project.json")
}

/// The project settings, or an empty object when there is no project file yet.
pub fn load_project(workspace: &Path) -> Result<Value> {
    let p = project_path(workspace);
    if p.exists() { Ok(serde_json::from_str(&std::fs::read_to_string(p)?)?) } else { Ok(Value::Object(Map::new())) }
}

/// Write the project settings (indent 1, like the Python version), via write-then-rename.
pub fn save_project(workspace: &Path, data: &Value) -> Result<()> {
    let p = project_path(workspace);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, pyfmt::dumps(data, 1))?;
    std::fs::rename(tmp, p)?;
    Ok(())
}
