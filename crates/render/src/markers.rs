//! Drawing markers onto a scaled map preview.

use pixelforge_core::markers::{cell_px, marker_color};
use pixelforge_core::{Sprite, Tilemap};
use serde_json::Value;

use crate::{Image, draw};

fn f(v: &Value, key: &str) -> f64 {
    v[key].as_f64().unwrap_or(0.0)
}

/// Draw markers onto a scaled map preview, each on its own level (levels above `top_level` are
/// hidden). Same as Python's `draw_markers`, pixel for pixel, with two gaps: marker name labels
/// (Pillow's bundled TrueType font) are not drawn, and path polylines wider than 4 px
/// (scale 5 and up) lack Pillow's rounded joints.
pub fn draw_markers(img: &mut Image, m: &Tilemap, ts: &Sprite, scale: usize, top_level: Option<usize>) {
    let last = top_level.unwrap_or(m.level_count() - 1);
    let s = scale as f64;
    let r = (scale * 3).max(4) as f64;
    let width = scale.max(2) as i32;
    for mk in &m.markers {
        let level = mk["level"].as_u64().unwrap_or(0) as usize;
        if level > last {
            continue;
        }
        let px = |gx: f64, gy: f64| {
            let (x, y) = cell_px(m, ts, gx, gy, level);
            (x * s, y * s)
        };
        let [cr, cg, cb] = marker_color(mk["type"].as_str().unwrap_or(""));
        let (solid, fill) = ([cr, cg, cb, 255], [cr, cg, cb, 90]);
        // One layer per marker so translucent fills blend.
        let mut over = Image::new(img.width, img.height);
        match mk["shape"].as_str() {
            Some("point") => {
                let (cx, cy) = px(f(mk, "x"), f(mk, "y"));
                let d = [(cx, cy - r), (cx + r, cy), (cx, cy + r), (cx - r, cy)];
                draw::polygon_fill(&mut over, &d, solid);
                draw::polygon_outline(&mut over, &d, [0, 0, 0, 255]);
            }
            Some("rect") => {
                let (x, y, w, h) = (f(mk, "x"), f(mk, "y"), f(mk, "w"), f(mk, "h"));
                let mut pts = vec![px(x, y), px(x + w, y), px(x + w, y + h), px(x, y + h)];
                draw::polygon_fill(&mut over, &pts, fill);
                pts.push(pts[0]);
                draw::line(&mut over, &pts, width, solid);
            }
            _ => {
                let pts: Vec<(f64, f64)> = mk["points"]
                    .as_array()
                    .map(|a| a.iter().map(|p| px(p[0].as_f64().unwrap_or(0.0), p[1].as_f64().unwrap_or(0.0))).collect())
                    .unwrap_or_default();
                draw::line(&mut over, &pts, width, solid);
                for w in pts.windows(2) {
                    let ((x0, y0), (x1, y1)) = (w[0], w[1]);
                    let (ang, n) = ((y1 - y0).atan2(x1 - x0), r * 1.5);
                    let back = |a: f64| (x1 - n * (ang + a).cos(), y1 - n * (ang + a).sin());
                    draw::polygon_fill(&mut over, &[(x1, y1), back(-0.45), back(0.45)], solid);
                }
            }
        }
        img.alpha_composite(&over, 0, 0);
    }
}
