//! Templates: a rectangle of map cells (and markers) saved by name, stamped elsewhere.

use serde_json::{Map, Number, Value};

use crate::pyfmt::repr_str;
use crate::sprite::{Sprite, Terrain};
use crate::tilemap::{MapLayer, Orientation, Tilemap};
use crate::{Error, Result};

pub const TEMPLATE_FORMAT: &str = "pixelforge-template/1";
/// Layers derived from the floor above / the walls around, so never copied.
pub const TEMPLATE_SKIP: [&str; 2] = ["ceiling", "shadow"];

/// A saved region. `levels[k]` holds that level's layers (name → rows of space-separated cells),
/// in layer order; layers with no tiles in the region are left out.
#[derive(Clone, Debug, PartialEq)]
pub struct Template {
    pub name: String,
    pub tileset: String,
    pub orientation: Orientation,
    pub width: usize,
    pub height: usize,
    pub levels: Vec<Vec<(String, Vec<String>)>>,
    /// Markers inside the region, positions relative to its corner (kept as JSON).
    pub markers: Vec<Value>,
}

fn orientation_str(o: Orientation) -> &'static str {
    match o {
        Orientation::Orthogonal => "orthogonal",
        Orientation::Isometric => "isometric",
    }
}

fn bad(msg: impl Into<String>) -> Error {
    Error::Invalid(msg.into())
}

impl Template {
    /// The `pixelforge-template/1` JSON, key for key as the Python version writes it.
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("format".into(), TEMPLATE_FORMAT.into());
        m.insert("name".into(), self.name.clone().into());
        m.insert("tileset".into(), self.tileset.clone().into());
        m.insert("orientation".into(), orientation_str(self.orientation).into());
        m.insert("width".into(), self.width.into());
        m.insert("height".into(), self.height.into());
        let levels = self
            .levels
            .iter()
            .map(|lv| {
                Value::Object(lv.iter().map(|(n, rows)| (n.clone(), Value::from(rows.clone()))).collect::<Map<String, Value>>())
            })
            .collect::<Vec<_>>();
        m.insert("levels".into(), Value::Array(levels));
        if !self.markers.is_empty() {
            m.insert("markers".into(), Value::Array(self.markers.clone()));
        }
        Value::Object(m)
    }

    /// Parse the template JSON.
    pub fn from_json(v: &Value) -> Result<Template> {
        let get_str = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string).ok_or_else(|| bad(format!("Template: missing {k}")));
        let get_n = |k: &str| v.get(k).and_then(Value::as_u64).map(|n| n as usize).ok_or_else(|| bad(format!("Template: missing {k}")));
        let orientation = match get_str("orientation")?.as_str() {
            "orthogonal" => Orientation::Orthogonal,
            "isometric" => Orientation::Isometric,
            other => return Err(bad(format!("Template: unknown orientation {other:?}"))),
        };
        let mut levels = Vec::new();
        for lv in v.get("levels").and_then(Value::as_array).ok_or_else(|| bad("Template: missing levels"))? {
            let obj = lv.as_object().ok_or_else(|| bad("Template: a level is not an object"))?;
            let mut layers = Vec::new();
            for (name, rows) in obj {
                let rows = rows
                    .as_array()
                    .and_then(|a| a.iter().map(|r| r.as_str().map(str::to_string)).collect::<Option<Vec<_>>>())
                    .ok_or_else(|| bad(format!("Template: layer {name} is not a list of rows")))?;
                layers.push((name.clone(), rows));
            }
            levels.push(layers);
        }
        let markers = v.get("markers").and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(Template {
            name: get_str("name")?,
            tileset: get_str("tileset")?,
            orientation,
            width: get_n("width")?,
            height: get_n("height")?,
            levels,
            markers,
        })
    }
}

// --- JSON number helpers: Python int/float arithmetic on marker fields ------------------

fn num_of(v: &Value, what: &str) -> Result<Number> {
    match v {
        Value::Number(n) => Ok(n.clone()),
        _ => Err(bad(format!("Marker field {what} is not a number"))),
    }
}

fn from_f64(f: f64) -> Result<Value> {
    Number::from_f64(f).map(Value::Number).ok_or_else(|| bad("Marker position is not finite"))
}

/// `a + b` with Python semantics (int stays int, anything with a float is a float).
fn nadd(a: &Value, b: &Value) -> Result<Value> {
    let (a, b) = (num_of(a, "x/y")?, num_of(b, "x/y")?);
    if let (Some(i), Some(j)) = (a.as_i64(), b.as_i64()) {
        return i.checked_add(j).map(Value::from).ok_or_else(|| bad("Marker position overflow"));
    }
    from_f64(a.as_f64().unwrap_or(0.0) + b.as_f64().unwrap_or(0.0))
}

/// `a - b`.
fn nsub(a: &Value, b: &Value) -> Result<Value> {
    let (an, bn) = (num_of(a, "x/y")?, num_of(b, "x/y")?);
    if let (Some(i), Some(j)) = (an.as_i64(), bn.as_i64()) {
        return i.checked_sub(j).map(Value::from).ok_or_else(|| bad("Marker position overflow"));
    }
    from_f64(an.as_f64().unwrap_or(0.0) - bn.as_f64().unwrap_or(0.0))
}

fn nf(v: &Value) -> Result<f64> {
    num_of(v, "x/y")?.as_f64().ok_or_else(|| bad("Marker position is not a number"))
}

fn field<'a>(mk: &'a Value, key: &str) -> Result<&'a Value> {
    mk.get(key).ok_or_else(|| bad(format!("Marker has no {key}")))
}

fn level_of(mk: &Value) -> Result<i64> {
    match mk.get("level") {
        None => Ok(0),
        Some(v) => v.as_i64().ok_or_else(|| bad("Marker level is not an integer")),
    }
}

/// A marker moved by (dx, dy) cells and dl levels (positions are cells; paths carry points).
pub fn shift_marker(mk: &Value, dx: i64, dy: i64, dl: i64) -> Result<Value> {
    let obj = mk.as_object().ok_or_else(|| bad("Marker is not an object"))?;
    let mut out = obj.clone();
    out.insert("x".into(), nadd(field(mk, "x")?, &dx.into())?);
    out.insert("y".into(), nadd(field(mk, "y")?, &dy.into())?);
    out.insert("level".into(), (level_of(mk)? + dl).into());
    if let Some(points) = mk.get("points") {
        let pts = points.as_array().ok_or_else(|| bad("Marker points is not a list"))?;
        let mut moved = Vec::with_capacity(pts.len());
        for p in pts {
            let (px, py) = pair(p)?;
            moved.push(Value::Array(vec![nadd(px, &dx.into())?, nadd(py, &dy.into())?]));
        }
        out.insert("points".into(), Value::Array(moved));
    }
    Ok(Value::Object(out))
}

fn pair(p: &Value) -> Result<(&Value, &Value)> {
    match p.as_array().map(Vec::as_slice) {
        Some([a, b]) => Ok((a, b)),
        _ => Err(bad("Marker point is not an [x, y] pair")),
    }
}

/// Copy a rectangle of cells from `levels` levels starting at `level`. Empty cells (-1) mean
/// "leave alone" when the template is stamped. Markers that start inside are kept, relative.
#[allow(clippy::too_many_arguments)]
pub fn make_template(m: &Tilemap, name: &str, x: usize, y: usize, w: usize, h: usize, level: usize, levels: usize) -> Result<Template> {
    if w < 1 || h < 1 || x + w > m.cols || y + h > m.rows {
        return Err(bad(format!("Region {w}x{h} at ({x}, {y}) is outside the {}x{} map", m.cols, m.rows)));
    }
    if levels < 1 || level + levels > m.level_count() {
        return Err(bad(format!(
            "Levels {level}..{} don't exist; map has levels 0..{}",
            level + levels - 1,
            m.level_count() - 1
        )));
    }
    let mut out = Vec::new();
    for lv in level..level + levels {
        let mut layers: Vec<(String, Vec<String>)> = Vec::new();
        for l in m.level_layers(lv) {
            let region = |row: usize| &l.cells[(y + row) * m.cols + x..(y + row) * m.cols + x + w];
            let rows: Vec<String> = (0..h).map(|r| region(r).iter().map(i32::to_string).collect::<Vec<_>>().join(" ")).collect();
            if !TEMPLATE_SKIP.contains(&l.name.as_str()) && (0..h).any(|r| region(r).iter().any(|&v| v >= 0)) {
                match layers.iter_mut().find(|(n, _)| *n == l.name) {
                    Some(slot) => slot.1 = rows, // a dict: a repeated name overwrites in place
                    None => layers.push((l.name.clone(), rows)),
                }
            }
        }
        out.push(layers);
    }
    if out.iter().all(Vec::is_empty) {
        return Err(bad("That region is empty: nothing to save"));
    }
    let (xi, yi, wi, hi) = (x as i64, y as i64, w as i64, h as i64);
    let mut inside = Vec::new();
    for k in &m.markers {
        let kl = level_of(k)?;
        let (kx, ky) = (nf(field(k, "x")?)?, nf(field(k, "y")?)?);
        if (level as i64) <= kl && kl < (level + levels) as i64 && xi as f64 <= kx && kx < (xi + wi) as f64 && yi as f64 <= ky && ky < (yi + hi) as f64 {
            inside.push(shift_marker(k, -xi, -yi, -(level as i64))?);
        }
    }
    Ok(Template {
        name: name.to_string(),
        tileset: m.tileset.clone(),
        orientation: m.orientation,
        width: w,
        height: h,
        levels: out,
        markers: inside,
    })
}

/// Stamp a template with its top-left at (x, y) on `level` (and up). Does not re-join walls:
/// callers run the retile passes on the returned levels. Returns the levels touched.
#[allow(clippy::too_many_arguments)]
pub fn place_template(
    m: &mut Tilemap,
    ts: &Sprite,
    t: &Template,
    x: usize,
    y: usize,
    level: usize,
    replace: bool,
    mirror_x: bool,
    mirror_y: bool,
) -> Result<Vec<usize>> {
    let (w, h) = (t.width, t.height);
    if t.tileset != m.tileset {
        return Err(bad(format!(
            "Template {} is for tileset {}, map uses {}",
            repr_str(&t.name),
            repr_str(&t.tileset),
            repr_str(&m.tileset)
        )));
    }
    if t.orientation != m.orientation {
        return Err(bad(format!(
            "Template {} is {}, map is {}",
            repr_str(&t.name),
            orientation_str(t.orientation),
            orientation_str(m.orientation)
        )));
    }
    if (mirror_x || mirror_y) && m.orientation == Orientation::Isometric {
        return Err(bad("Mirroring is only for top-down maps (iso walls would need west/north swapped)"));
    }
    if x + w > m.cols || y + h > m.rows {
        return Err(bad(format!("Template is {w}x{h}; at ({x}, {y}) it doesn't fit the {}x{} map", m.cols, m.rows)));
    }
    let top = level as i64 + t.levels.len() as i64 - 1;
    if top > m.levels.len() as i64 {
        return Err(bad(format!(
            "Template needs levels {level}..{top} but the map has 0..{}; use add_level first",
            m.levels.len()
        )));
    }
    for (k, layers) in t.levels.iter().enumerate() {
        for (name, rows) in layers {
            let li = ensure_layer(m, ts, name, level + k);
            let cols = m.cols;
            let cells = &mut layer_mut(m, level + k)[li].cells;
            for (dy, row) in rows.iter().enumerate() {
                let vals = row
                    .split_whitespace()
                    .map(|v| v.parse::<i32>().map_err(|_| bad(format!("Template layer {name}: bad cell {v:?}"))))
                    .collect::<Result<Vec<_>>>()?;
                if dy >= h || vals.len() > w {
                    return Err(bad(format!("Template layer {name} is larger than {w}x{h}")));
                }
                let sy = y + if mirror_y { h - 1 - dy } else { dy };
                for (dx, v) in vals.into_iter().enumerate() {
                    let sx = x + if mirror_x { w - 1 - dx } else { dx };
                    if v >= 0 || replace {
                        // replace also clears where the template is empty
                        cells[sy * cols + sx] = v;
                    }
                }
            }
        }
    }
    if !t.markers.is_empty() {
        let mut max_id = 0;
        for k in &m.markers {
            max_id = max_id.max(field(k, "id")?.as_i64().unwrap_or(0));
        }
        for (nxt, mk) in (max_id + 1..).zip(&t.markers) {
            let mut k = shift_marker(mk, x as i64, y as i64, level as i64)?;
            if mirror_x || mirror_y {
                k = mirror_marker(&k, x as i64, y as i64, w as i64, h as i64, mirror_x, mirror_y)?;
            }
            let base = field(&k, "name")?.as_str().ok_or_else(|| bad("Marker name is not a string"))?.to_string();
            let (mut name, mut n) = (base.clone(), 2);
            // names are unique per map: guard, guard_2, ...
            while m.markers.iter().any(|o| o.get("name").and_then(Value::as_str) == Some(name.as_str())) {
                name = format!("{base}_{n}");
                n += 1;
            }
            let mut obj = k.as_object().cloned().unwrap_or_default();
            obj.insert("id".into(), nxt.into());
            obj.insert("name".into(), name.into());
            m.markers.push(Value::Object(obj));
        }
    }
    Ok((level as i64..=top).map(|l| l as usize).collect())
}

/// Mirror a stamped marker inside the template's footprint (rects mirror by their far edge).
fn mirror_marker(k: &Value, x: i64, y: i64, w: i64, h: i64, mx: bool, my: bool) -> Result<Value> {
    let fx = |p: &Value| nsub(&Value::from(2 * x + w), p);
    let fy = |p: &Value| nsub(&Value::from(2 * y + h), p);
    let zero = Value::from(0);
    let kw = k.get("w").unwrap_or(&zero);
    let kh = k.get("h").unwrap_or(&zero);
    let mut out = k.as_object().ok_or_else(|| bad("Marker is not an object"))?.clone();
    if mx {
        out.insert("x".into(), fx(&nadd(field(k, "x")?, kw)?)?);
    }
    if my {
        out.insert("y".into(), fy(&nadd(field(k, "y")?, kh)?)?);
    }
    if let Some(points) = k.get("points") {
        let mut pts = Vec::new();
        for p in points.as_array().ok_or_else(|| bad("Marker points is not a list"))? {
            let (px, py) = pair(p)?;
            let nx = if mx { fx(px)? } else { px.clone() };
            let ny = if my { fy(py)? } else { py.clone() };
            pts.push(Value::Array(vec![nx, ny]));
        }
        let first = pts.first().cloned().ok_or_else(|| bad("list index out of range"))?;
        let (fx0, fy0) = pair(&first).map(|(a, b)| (a.clone(), b.clone()))?;
        out.insert("points".into(), Value::Array(pts));
        out.insert("x".into(), fx0);
        out.insert("y".into(), fy0);
    }
    Ok(Value::Object(out))
}

/// A throwaway map holding just the template, for rendering previews.
pub fn template_tilemap(t: &Template) -> Result<Tilemap> {
    if !(1..=256).contains(&t.width) || !(1..=256).contains(&t.height) {
        return Err(bad("Map size must be 1..256 tiles per side"));
    }
    let parse = |layers: &[(String, Vec<String>)]| -> Result<Vec<MapLayer>> {
        layers
            .iter()
            .map(|(n, rows)| {
                let cells = rows
                    .iter()
                    .flat_map(|r| r.split_whitespace())
                    .map(|v| v.parse::<i32>().map_err(|_| bad(format!("Template layer {n}: bad cell {v:?}"))))
                    .collect::<Result<Vec<_>>>()?;
                if rows.len() != t.height || cells.len() != t.width * t.height {
                    return Err(bad(format!("Template layer {n} does not match the template size")));
                }
                Ok(MapLayer { name: n.clone(), cells, visible: true })
            })
            .collect()
    };
    let first = t.levels.first().ok_or_else(|| bad("Template has no levels"))?;
    Ok(Tilemap {
        name: t.name.clone(),
        tileset: t.tileset.clone(),
        cols: t.width,
        rows: t.height,
        orientation: t.orientation,
        layers: parse(first)?,
        levels: t.levels[1..].iter().map(|lv| parse(lv)).collect::<Result<_>>()?,
        level_height: 0,
        markers: Vec::new(),
        extra: Map::new(),
    })
}

// --- private copies of layer helpers ----------------------------------------------------

fn layer_mut(m: &mut Tilemap, level: usize) -> &mut Vec<MapLayer> {
    if level == 0 { &mut m.layers } else { &mut m.levels[level - 1] }
}

// TODO(merge): dedupe with tiles::is_roof
fn is_roof(t: &Terrain) -> bool {
    t.kind == "roof" || t.name.starts_with("roof")
}

// TODO(merge): dedupe with tiles::layer_order
fn layer_order(ts: &Sprite) -> Vec<String> {
    if ts.iso_floor.is_some() {
        let mut v = vec!["floor".to_string()];
        v.extend(ts.terrains.iter().map(|t| t.name.clone()));
        v.extend(["shadow", "west_wall", "north_wall", "object", "ceiling"].map(String::from));
        v
    } else {
        let mut v = vec!["ground".to_string()];
        v.extend(ts.terrains.iter().filter(|t| !is_roof(t)).map(|t| t.name.clone()));
        v.push("deco".into());
        v.extend(ts.terrains.iter().filter(|t| is_roof(t)).map(|t| t.name.clone()));
        v
    }
}

/// Index of the named layer on a level, creating it at its place in the layer order if missing.
// TODO(merge): dedupe with tiles::ensure_layer
fn ensure_layer(m: &mut Tilemap, ts: &Sprite, name: &str, level: usize) -> usize {
    if let Some(i) = layer_mut(m, level).iter().position(|l| l.name == name) {
        return i;
    }
    let order = layer_order(ts);
    let rank = |n: &str| order.iter().position(|o| o == n).map_or(order.len() as f64 - 0.5, |p| p as f64);
    let (cols, rows) = (m.cols, m.rows);
    let layers = layer_mut(m, level);
    let at = layers.iter().position(|l| rank(&l.name) > rank(name)).unwrap_or(layers.len());
    layers.insert(at, MapLayer { name: name.to_string(), cells: vec![-1; cols * rows], visible: true });
    at
}
