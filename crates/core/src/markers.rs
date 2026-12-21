//! Map markers (spawns, triggers, paths, lights): validated construction, colors and the
//! cell-to-pixel mapping. Markers stay `serde_json::Value`s inside [`Tilemap`] so unknown
//! fields survive; these are helpers around that shape.

use serde_json::{Map, Number, Value, json};

use crate::{Error, Result, Sprite, Tilemap, tilemap::Orientation};

/// Allowed marker shapes.
pub const MARKER_SHAPES: [&str; 3] = ["point", "rect", "path"];

fn num(v: f64) -> Value {
    Number::from_f64(v).map_or(Value::Null, Value::Number)
}

/// A validated marker. Coordinates are in cells, floats allowed: a point at (3.5, 4.5) is the
/// center of cell (3, 4); a rect covers x..x+w, y..y+h; a path's x, y mirror its first point.
/// Same as Python's `make_marker`; the JSON keys are in the same order. `w` and `h` are written
/// as floats for rects (Python keeps whatever number it was given) and as 0 otherwise.
#[allow(clippy::too_many_arguments)]
pub fn make_marker(
    m: &Tilemap,
    id: i64,
    name: &str,
    kind: &str,
    shape: &str,
    level: i64,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    points: Option<&[[f64; 2]]>,
    props: Option<&Map<String, Value>>,
) -> Result<Value> {
    if !MARKER_SHAPES.contains(&shape) {
        return Err(Error::Invalid(format!("shape must be one of {}", MARKER_SHAPES.join(", "))));
    }
    if level < 0 || level >= m.level_count() as i64 {
        return Err(Error::Invalid(format!("No level {level}; map has levels 0..{}", m.level_count() - 1)));
    }
    let props = props.cloned().unwrap_or_default();
    for (k, v) in &props {
        if !matches!(v, Value::String(_) | Value::Number(_) | Value::Bool(_)) {
            return Err(Error::Invalid(format!("Property '{k}' must be a string, number or boolean")));
        }
    }
    let inside = |px: f64, py: f64| 0.0 <= px && px <= m.cols as f64 && 0.0 <= py && py <= m.rows as f64;
    let (mut x, mut y, mut w, mut h) = (x, y, w, h);
    let mut pts: Vec<[f64; 2]> = Vec::new();
    if shape == "path" {
        pts = points.unwrap_or(&[]).to_vec();
        if pts.len() < 2 {
            return Err(Error::Invalid("A path needs at least 2 points".into()));
        }
        (x, y) = (pts[0][0], pts[0][1]);
        (w, h) = (0.0, 0.0);
    } else if shape == "point" {
        (w, h) = (0.0, 0.0);
    } else if w <= 0.0 || h <= 0.0 {
        return Err(Error::Invalid("A rect needs w and h > 0".into()));
    }
    let corners = if pts.is_empty() { vec![[x, y], [x + w, y + h]] } else { pts.clone() };
    if !corners.iter().all(|c| inside(c[0], c[1])) {
        return Err(Error::Invalid(format!("Marker is outside the {}x{} map", m.cols, m.rows)));
    }
    let size = |v: f64| if shape == "rect" { num(v) } else { json!(0) };
    Ok(json!({
        "id": id, "name": name, "type": kind, "shape": shape, "level": level,
        "x": num(x), "y": num(y), "w": size(w), "h": size(h),
        "points": pts.iter().map(|p| json!([num(p[0]), num(p[1])])).collect::<Vec<_>>(),
        "props": props,
    }))
}

/// CRC-32 (IEEE), as `zlib.crc32`.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// Stable color per marker type (hash of the name), so "spawn" is the same color everywhere.
pub fn marker_color(kind: &str) -> [u8; 3] {
    let hue = (crc32(kind.as_bytes()) % 360) as f64 / 360.0;
    // colorsys.hsv_to_rgb(hue, .75, 1)
    let (s, v) = (0.75f64, 1.0f64);
    let i = (hue * 6.0) as i64;
    let f = hue * 6.0 - i as f64;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    let (r, g, b) = match i.rem_euclid(6) {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    [r, g, b].map(|c| (c * 255.0).round_ties_even() as u8)
}

/// Pixels between isometric levels, 0 when the tileset isn't isometric.
fn level_height(m: &Tilemap, ts: &Sprite) -> usize {
    crate::autotile::level_height(m, ts).unwrap_or(0)
}

/// Map-image pixel of a cell-grid point (cell corner at integers) on a level's floor plane.
/// Orthogonal maps scale by the tile size; isometric ones follow the floor diamond.
pub fn cell_px(m: &Tilemap, ts: &Sprite, gx: f64, gy: f64, level: usize) -> (f64, f64) {
    if m.orientation != Orientation::Isometric {
        let (tw, th) = ts.tile_grid().map_or((0, 0), |g| (g.0, g.1));
        return (gx * tw as f64, gy * th as f64);
    }
    let (Some((_, th, _, _)), Some([fw, fh])) = (ts.tile_grid(), ts.iso_floor) else { return (0.0, 0.0) };
    let (fw, fh) = (fw as f64, fh as f64);
    let ox = ((m.rows - 1) * fw as usize / 2) as f64;
    let oy = (th as f64 - fh) + ((m.level_count() - 1) * level_height(m, ts)) as f64;
    (ox + fw / 2.0 + (gx - gy) * fw / 2.0, oy + (gx + gy) * fh / 2.0 - (level * level_height(m, ts)) as f64)
}

/// The inverse of [`cell_px`]: the cell-grid point under a map-image pixel on a level's floor plane.
/// The cell is (gx.floor(), gy.floor()).
pub fn grid_at(m: &Tilemap, ts: &Sprite, px: f64, py: f64, level: usize) -> (f64, f64) {
    let (x0, y0) = cell_px(m, ts, 0.0, 0.0, level);
    let (x1, _) = cell_px(m, ts, 1.0, 0.0, level);
    let (_, y1) = cell_px(m, ts, 0.0, 1.0, level);
    if m.orientation != Orientation::Isometric {
        let (sx, sy) = (x1 - x0, y1 - y0);
        return if sx > 0.0 && sy > 0.0 { ((px - x0) / sx, (py - y0) / sy) } else { (0.0, 0.0) };
    }
    // One step in gx moves (+fw/2, +fh/2); one in gy moves (-fw/2, +fh/2).
    let (hw, hh) = (x1 - x0, y1 - y0);
    if hw <= 0.0 || hh <= 0.0 {
        return (0.0, 0.0);
    }
    let (u, v) = ((px - x0) / hw, (py - y0) / hh); // u = gx - gy, v = gx + gy
    ((u + v) / 2.0, (v - u) / 2.0)
}

/// The map's markers of type "light".
pub fn light_markers(m: &Tilemap) -> Vec<&Value> {
    m.markers.iter().filter(|k| k["type"] == "light").collect()
}

/// Default light color.
pub const LIGHT_COLOR: &str = "#ffd890";

/// Python's `parse_color`: "#rrggbb" (the "#" optional) to RGB; falsy or unparseable values fall
/// back to `default`.
pub fn parse_color(s: Option<&Value>, default: &str) -> [u8; 3] {
    let text = match s {
        None | Some(Value::Null) | Some(Value::Bool(false)) => default.to_string(),
        Some(Value::String(t)) if t.is_empty() => default.to_string(),
        Some(Value::String(t)) => t.clone(),
        Some(other) => other.to_string(),
    };
    let t = text.trim_start_matches('#');
    let byte = |i: usize| -> Option<u8> {
        let part: String = t.chars().skip(i).take(2).collect();
        if part.is_empty() { None } else { u8::from_str_radix(&part, 16).ok() }
    };
    match (byte(0), byte(2), byte(4)) {
        (Some(r), Some(g), Some(b)) => [r, g, b],
        _ if text == default => [0, 0, 0],
        _ => parse_color(None, default),
    }
}
