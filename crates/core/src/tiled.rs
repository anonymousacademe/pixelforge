//! Tiled export: tilesets as `.tsx`, maps as `.tmx` (XML, CSV layers) and `.tmj` (JSON), with
//! game data (tile kinds, walls, stairs, markers) as custom properties. Output is byte-identical
//! to the Python exporter.
//!
//! The functions build text; none of them writes the tileset PNG. Callers render the tileset image
//! (pixelforge-render composite of frame 0) and save it under the `png_name` given to [`tsx_text`].

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::pyfmt::{dumps, fmt_g, quoteattr, str_of};
use crate::sprite::{Sprite, Terrain};
use crate::tilemap::{MapLayer, Orientation, Tilemap};
use crate::{Error, Result};

/// Wang color per terrain, cycling.
pub const WANG_COLORS: [&str; 8] = ["#ff4d4d", "#4dff88", "#4da6ff", "#ffd24d", "#d24dff", "#4dffff", "#ff9f4d", "#9fff4d"];

// TODO(merge): dedupe with tiles::DIRS / BIT
const DIRS: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
// TODO(merge): dedupe with tiles::WALL_SIDES
const WALL_SIDES: [&str; 2] = ["west", "north"];

fn bad(msg: impl Into<String>) -> Error {
    Error::Invalid(msg.into())
}

/// The map as Tiled text: the `.tmx` XML and the `.tmj` JSON.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TiledMap {
    pub tmx: String,
    pub tmj: String,
}

// TODO(merge): dedupe with tiles::is_roof
fn is_roof(t: &Terrain) -> bool {
    t.kind == "roof" || t.name.starts_with("roof")
}

/// Names of the top-down layers that hold roofs (one per roof terrain).
// TODO(merge): dedupe with tiles::roof_layers
fn roof_layers(ts: &Sprite) -> Vec<&str> {
    if ts.iso_floor.is_some() { Vec::new() } else { ts.terrains.iter().filter(|t| is_roof(t)).map(|t| t.name.as_str()).collect() }
}

// TODO(merge): dedupe with tiles::level_height
fn level_height(m: &Tilemap, ts: &Sprite) -> Result<i64> {
    if m.level_height != 0 {
        return Ok(m.level_height as i64);
    }
    let (_, th, _, _) = ts.tile_grid().ok_or_else(|| bad(format!("{} is not a tileset", ts.name)))?;
    let [_, fh] = ts.iso_floor.ok_or_else(|| bad(format!("{} has no iso floor size", ts.name)))?;
    Ok(th as i64 - fh as i64)
}

fn orientation_str(o: Orientation) -> &'static str {
    match o {
        Orientation::Orthogonal => "orthogonal",
        Orientation::Isometric => "isometric",
    }
}

/// Game-facing data per tile (index → ordered properties): its kind, what a wall-set piece is
/// (wall = straight/door/window/low/lowdoor/post, passable for doors), slabs, and `tile_props`
/// such as stairs and ladders.
pub fn tile_properties(ts: &Sprite) -> Result<std::collections::BTreeMap<i64, Map<String, Value>>> {
    let mut out: std::collections::BTreeMap<i64, Map<String, Value>> = Default::default();
    for (t, kind) in &ts.tile_kinds {
        let t: i64 = t.parse().map_err(|_| bad(format!("tile_kinds key {t:?} is not a tile index")))?;
        out.entry(t).or_default().insert("kind".into(), kind.clone().into());
    }
    for ws in &ts.wall_sets {
        for (key, &t) in &ws.tiles {
            let p = out.entry(t as i64).or_default();
            p.insert("wall_set".into(), ws.name.clone().into());
            let mut parts = key.split(':');
            let side = parts.next().unwrap_or("");
            if WALL_SIDES.contains(&side) {
                let kind = parts.next().ok_or_else(|| bad(format!("wall key {key:?} has no kind")))?;
                p.insert("wall".into(), kind.into());
                p.insert("passable".into(), matches!(kind, "door" | "lowdoor").into());
            } else if key.starts_with("post") {
                p.insert("wall".into(), "post".into());
            } else {
                p.insert("slab".into(), key.chars().skip(5).collect::<String>().into());
            }
        }
    }
    if let Some(props) = ts.extra.get("tile_props").and_then(Value::as_object) {
        for (t, v) in props {
            let t: i64 = t.parse().map_err(|_| bad(format!("tile_props key {t:?} is not a tile index")))?;
            if let Some(obj) = v.as_object() {
                let p = out.entry(t).or_default();
                for (k, val) in obj {
                    p.insert(k.clone(), val.clone());
                }
            }
        }
    }
    Ok(out)
}

/// The `.tsx` tileset text. `png_name` is the tileset image's file name (relative to the tsx).
pub fn tsx_text(ts: &Sprite, png_name: &str) -> Result<String> {
    let (tw, th, cols, rows) = ts.tile_grid().ok_or_else(|| bad(format!("{} is not a tileset; set a tile size first", ts.name)))?;
    let mut lines = vec![
        r#"<?xml version="1.0" encoding="UTF-8"?>"#.to_string(),
        format!(
            "<tileset version=\"1.10\" tiledversion=\"1.11.0\" name={} tilewidth=\"{tw}\" tileheight=\"{th}\" tilecount=\"{}\" columns=\"{cols}\">",
            quoteattr(&ts.name),
            cols * rows
        ),
        format!(" <image source={} width=\"{}\" height=\"{}\"/>", quoteattr(png_name), ts.width, ts.height),
    ];
    for (tid, props) in tile_properties(ts)? {
        lines.push(format!(" <tile id=\"{tid}\">"));
        lines.push("  <properties>".into());
        for (k, v) in &props {
            let typ = match v {
                Value::Bool(_) => " type=\"bool\"",
                Value::Number(n) if n.is_i64() || n.is_u64() => " type=\"int\"",
                _ => "",
            };
            let val = match v {
                Value::Bool(b) => b.to_string(),
                other => str_of(other),
            };
            lines.push(format!("   <property name={}{typ} value={}/>", quoteattr(k), quoteattr(&val)));
        }
        lines.push("  </properties>".into());
        lines.push(" </tile>".into());
    }
    if !ts.terrains.is_empty() {
        lines.push(" <wangsets>".into());
        lines.push("  <wangset name=\"terrains\" type=\"mixed\" tile=\"-1\">".into());
        for (i, t) in ts.terrains.iter().enumerate() {
            let tile = t.tiles.get("255").ok_or_else(|| bad(format!("terrain {} has no tile for mask 255", t.name)))?;
            lines.push(format!(
                "   <wangcolor name={} color=\"{}\" tile=\"{tile}\" probability=\"1\"/>",
                quoteattr(&t.name),
                WANG_COLORS[i % WANG_COLORS.len()]
            ));
        }
        for (i, t) in ts.terrains.iter().enumerate() {
            let i = i + 1;
            let mut tiles: Vec<(&String, &i32)> = t.tiles.iter().collect();
            tiles.sort_by_key(|(_, tile)| **tile); // stable, like Python's sorted(key=tile)
            for (mask, tile) in tiles {
                let mask: u32 = mask.parse().map_err(|_| bad(format!("terrain {}: bad mask {mask:?}", t.name)))?;
                let wid = (0..DIRS.len()).map(|b| if mask & (1 << b) != 0 { i } else { 0 }.to_string()).collect::<Vec<_>>().join(",");
                lines.push(format!("   <wangtile tileid=\"{tile}\" wangid=\"{wid}\"/>"));
            }
        }
        lines.push("  </wangset>".into());
        lines.push(" </wangsets>".into());
    }
    lines.push("</tileset>".into());
    Ok(lines.join("\n") + "\n")
}

/// Write the `.tsx` to `path` (creating folders) and return the path.
pub fn write_tsx(ts: &Sprite, png_name: &str, path: &Path) -> Result<PathBuf> {
    write_text(path, &tsx_text(ts, png_name)?)?;
    Ok(path.to_path_buf())
}

fn write_text(path: &Path, text: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, text)?;
    Ok(())
}

fn prop_type(v: &Value) -> &'static str {
    match v {
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_i64() || n.is_u64() => "int",
        Value::Number(_) => "float",
        _ => "string",
    }
}

fn prop_value_text(v: &Value) -> String {
    match v {
        Value::Bool(b) => b.to_string(),
        other => str_of(other),
    }
}

fn prop_xml(props: &[(String, Value)], indent: &str) -> Vec<String> {
    let mut out = vec![format!("{indent}<properties>")];
    for (k, v) in props {
        out.push(format!("{indent} <property name={} type=\"{}\" value={}/>", quoteattr(k), prop_type(v), quoteattr(&prop_value_text(v))));
    }
    out.push(format!("{indent}</properties>"));
    out
}

fn prop_json(props: &Map<String, Value>) -> Vec<Value> {
    props
        .iter()
        .map(|(k, v)| {
            let mut o = Map::new();
            o.insert("name".into(), k.clone().into());
            o.insert("type".into(), prop_type(v).into());
            o.insert("value".into(), v.clone());
            Value::Object(o)
        })
        .collect()
}

fn num(v: &Value) -> Result<f64> {
    v.as_f64().ok_or_else(|| bad("Marker field is not a number"))
}

/// `a * k` with Python semantics (int stays int).
fn scale(v: &Value, k: i64) -> Result<Value> {
    if let Some(i) = v.as_i64() {
        return i.checked_mul(k).map(Value::from).ok_or_else(|| bad("Marker position overflow"));
    }
    serde_json::Number::from_f64(num(v)? * k as f64).map(Value::Number).ok_or_else(|| bad("Marker position is not finite"))
}

fn req<'a>(mk: &'a Value, key: &str) -> Result<&'a Value> {
    mk.get(key).ok_or_else(|| bad(format!("Marker has no {key}")))
}

fn sub(a: &Value, b: &Value) -> Result<Value> {
    if let (Some(i), Some(j)) = (a.as_i64(), b.as_i64()) {
        return Ok(Value::from(i - j));
    }
    serde_json::Number::from_f64(num(a)? - num(b)?).map(Value::Number).ok_or_else(|| bad("Marker position is not finite"))
}

/// A level's markers as Tiled objects (JSON objects shaped like TMJ). Orthogonal maps use pixels
/// (cell * tile size). Isometric maps use Tiled's projected object space, where both axes are
/// scaled by the tile height of the map (the floor height).
pub fn marker_objects(m: &Tilemap, ts: &Sprite, level: usize) -> Result<Vec<Value>> {
    let (ux, uy) = if m.orientation == Orientation::Isometric {
        let [_, fh] = ts.iso_floor.ok_or_else(|| bad("isometric map needs a tileset with an iso floor"))?;
        (fh as i64, fh as i64)
    } else {
        let (tw, th, _, _) = ts.tile_grid().ok_or_else(|| bad("map needs a tileset"))?;
        (tw as i64, th as i64)
    };
    let mut out = Vec::new();
    for mk in &m.markers {
        if req(mk, "level")?.as_i64() != Some(level as i64) {
            continue;
        }
        let ty = req(mk, "type")?.clone();
        let mut o = Map::new();
        o.insert("id".into(), req(mk, "id")?.clone());
        o.insert("name".into(), req(mk, "name")?.clone());
        o.insert("type".into(), ty.clone());
        o.insert("class".into(), ty);
        o.insert("rotation".into(), 0.into());
        o.insert("visible".into(), true.into());
        o.insert("x".into(), scale(req(mk, "x")?, ux)?);
        o.insert("y".into(), scale(req(mk, "y")?, uy)?);
        o.insert("width".into(), 0.into());
        o.insert("height".into(), 0.into());
        match req(mk, "shape")?.as_str() {
            Some("point") => {
                o.insert("point".into(), true.into());
            }
            Some("rect") => {
                o.insert("width".into(), scale(req(mk, "w")?, ux)?);
                o.insert("height".into(), scale(req(mk, "h")?, uy)?);
            }
            _ => {
                let mut pts = Vec::new();
                for p in req(mk, "points")?.as_array().ok_or_else(|| bad("Marker points is not a list"))? {
                    let (a, b) = match p.as_array().map(Vec::as_slice) {
                        Some([a, b]) => (a, b),
                        _ => return Err(bad("Marker point is not an [x, y] pair")),
                    };
                    let mut pt = Map::new();
                    pt.insert("x".into(), scale(&sub(a, req(mk, "x")?)?, ux)?);
                    pt.insert("y".into(), scale(&sub(b, req(mk, "y")?)?, uy)?);
                    pts.push(Value::Object(pt));
                }
                o.insert("polyline".into(), Value::Array(pts));
            }
        }
        if let Some(props) = req(mk, "props")?.as_object().filter(|p| !p.is_empty()) {
            o.insert("properties".into(), Value::Array(prop_json(props)));
        }
        out.push(Value::Object(o));
    }
    Ok(out)
}

fn text_of(o: &Value, key: &str) -> Result<String> {
    Ok(str_of(o.get(key).ok_or_else(|| bad(format!("object has no {key}")))?))
}

fn g(o: &Value, key: &str) -> Result<String> {
    Ok(fmt_g(num(o.get(key).ok_or_else(|| bad(format!("object has no {key}")))?)?))
}

fn truthy_num(v: &Value) -> bool {
    v.as_f64().is_some_and(|f| f != 0.0)
}

fn object_xml(o: &Value, indent: &str) -> Result<Vec<String>> {
    let mut attrs = format!(
        "id=\"{}\" name={} type={} class={} x=\"{}\" y=\"{}\"",
        text_of(o, "id")?,
        quoteattr(&text_of(o, "name")?),
        quoteattr(&text_of(o, "type")?),
        quoteattr(&text_of(o, "class")?),
        g(o, "x")?,
        g(o, "y")?
    );
    if truthy_num(&o["width"]) || truthy_num(&o["height"]) {
        attrs += &format!(" width=\"{}\" height=\"{}\"", g(o, "width")?, g(o, "height")?);
    }
    let shape: Option<String> = if o.get("point").is_some() {
        Some("<point/>".into())
    } else if let Some(pl) = o.get("polyline").and_then(Value::as_array) {
        let pts = pl.iter().map(|p| Ok(format!("{},{}", g(p, "x")?, g(p, "y")?))).collect::<Result<Vec<_>>>()?;
        Some(format!("<polyline points=\"{}\"/>", pts.join(" ")))
    } else {
        None
    };
    if shape.is_none() && o.get("properties").is_none() {
        return Ok(vec![format!("{indent}<object {attrs}/>")]);
    }
    let mut out = vec![format!("{indent}<object {attrs}>")];
    if let Some(props) = o.get("properties").and_then(Value::as_array) {
        let list: Vec<(String, Value)> = props
            .iter()
            .map(|p| (p["name"].as_str().unwrap_or_default().to_string(), p["value"].clone()))
            .collect();
        out.extend(prop_xml(&list, &format!("{indent} ")));
    }
    if let Some(s) = shape {
        out.push(format!("{indent} {s}"));
    }
    out.push(format!("{indent}</object>"));
    Ok(out)
}

/// The map as Tiled `.tmx` (XML, CSV layers) and `.tmj` (JSON) text. Tile gid = index + 1.
/// Markers become an object group "markers" (inside each level's group on multi-level maps).
pub fn tmx_text(m: &Tilemap, ts: &Sprite, tsx_name: &str) -> Result<TiledMap> {
    let (tw, th) = if m.orientation == Orientation::Isometric {
        let [a, b] = ts.iso_floor.ok_or_else(|| bad("isometric map needs a tileset with an iso floor"))?;
        (a, b)
    } else {
        let (a, b, _, _) = ts.tile_grid().ok_or_else(|| bad(format!("{} is not a tileset", ts.name)))?;
        (a, b)
    };
    let mut has_markers = Vec::new();
    for lv in 0..m.level_count() {
        let mut any = false;
        for k in &m.markers {
            any |= req(k, "level")?.as_i64() == Some(lv as i64);
        }
        has_markers.push(any);
    }
    let n_layers = m.layers.len()
        + m.levels.iter().map(Vec::len).sum::<usize>()
        + if m.levels.is_empty() { 0 } else { m.level_count() }
        + has_markers.iter().filter(|&&b| b).count();
    let mut max_id = 0;
    for k in &m.markers {
        max_id = max_id.max(req(k, "id")?.as_i64().ok_or_else(|| bad("Marker id is not an integer"))?);
    }
    let next_object = max_id + 1;
    let orient = orientation_str(m.orientation);
    let mut lines = vec![
        r#"<?xml version="1.0" encoding="UTF-8"?>"#.to_string(),
        format!(
            "<map version=\"1.10\" tiledversion=\"1.11.0\" orientation=\"{orient}\" renderorder=\"right-down\" width=\"{}\" height=\"{}\" tilewidth=\"{tw}\" tileheight=\"{th}\" infinite=\"0\" nextlayerid=\"{}\" nextobjectid=\"{next_object}\">",
            m.cols,
            m.rows,
            n_layers + 1
        ),
        format!(" <tileset firstgid=\"1\" source={}/>", quoteattr(tsx_name)),
    ];
    let roofs = roof_layers(ts);

    let layer_xml = |lines: &mut Vec<String>, lid: &mut usize, l: &MapLayer, indent: &str| {
        *lid += 1;
        let csv = l.cells.chunks(m.cols).map(|row| row.iter().map(|t| (t + 1).to_string()).collect::<Vec<_>>().join(",")).collect::<Vec<_>>().join(",\n");
        let vis = if l.visible { "" } else { " visible=\"0\"" };
        lines.push(format!("{indent}<layer id=\"{lid}\" name={} width=\"{}\" height=\"{}\"{vis}>", quoteattr(&l.name), m.cols, m.rows));
        if roofs.contains(&l.name.as_str()) {
            // games fade these when the player walks inside
            lines.push(format!("{indent} <properties><property name=\"roof\" type=\"bool\" value=\"true\"/></properties>"));
        }
        lines.push(format!("{indent} <data encoding=\"csv\">\n{csv}\n</data>"));
        lines.push(format!("{indent}</layer>"));
    };
    let objects_xml = |lines: &mut Vec<String>, lid: &mut usize, level: usize, indent: &str| -> Result<()> {
        if !has_markers[level] {
            return Ok(());
        }
        *lid += 1;
        lines.push(format!("{indent}<objectgroup id=\"{lid}\" name=\"markers\">"));
        for o in marker_objects(m, ts, level)? {
            lines.extend(object_xml(&o, &format!("{indent} "))?);
        }
        lines.push(format!("{indent}</objectgroup>"));
        Ok(())
    };

    let mut lid = 0usize;
    if m.level_count() == 1 {
        for l in &m.layers {
            layer_xml(&mut lines, &mut lid, l, " ");
        }
        objects_xml(&mut lines, &mut lid, 0, " ")?;
    } else {
        // one group per level, raised by the level height
        let lh = level_height(m, ts)?;
        for level in 0..m.level_count() {
            lid += 1;
            lines.push(format!(" <group id=\"{lid}\" name=\"level {level}\" offsety=\"{}\">", -(level as i64) * lh));
            for l in m.level_layers(level) {
                layer_xml(&mut lines, &mut lid, l, "  ");
            }
            objects_xml(&mut lines, &mut lid, level, "  ")?;
            lines.push(" </group>".into());
        }
    }
    lines.push("</map>".into());
    let tmx = lines.join("\n") + "\n";

    let obj = |entries: Vec<(&str, Value)>| Value::Object(entries.into_iter().map(|(k, v)| (k.to_string(), v)).collect());
    let tile_layer = |l: &MapLayer, id: usize| -> Value {
        let mut o = obj(vec![
            ("id", id.into()),
            ("name", l.name.clone().into()),
            ("type", "tilelayer".into()),
            ("width", m.cols.into()),
            ("height", m.rows.into()),
            ("x", 0.into()),
            ("y", 0.into()),
            ("opacity", 1.into()),
            ("visible", l.visible.into()),
            ("data", Value::Array(l.cells.iter().map(|&t| Value::from(t + 1)).collect())),
        ]);
        if roofs.contains(&l.name.as_str())
            && let Value::Object(map) = &mut o
        {
            map.insert("properties".into(), Value::Array(vec![obj(vec![("name", "roof".into()), ("type", "bool".into()), ("value", true.into())])]));
        }
        o
    };
    let obj_layer = |level: usize, id: usize| -> Result<Value> {
        Ok(obj(vec![
            ("id", id.into()),
            ("name", "markers".into()),
            ("type", "objectgroup".into()),
            ("draworder", "topdown".into()),
            ("x", 0.into()),
            ("y", 0.into()),
            ("opacity", 1.into()),
            ("visible", true.into()),
            ("objects", Value::Array(marker_objects(m, ts, level)?)),
        ]))
    };
    let mut layers = Vec::new();
    let mut n = 0usize;
    if m.level_count() == 1 {
        for l in &m.layers {
            n += 1;
            layers.push(tile_layer(l, n));
        }
        if has_markers[0] {
            layers.push(obj_layer(0, n + 1)?);
        }
    } else {
        let lh = level_height(m, ts)?;
        for (level, &with_markers) in has_markers.iter().enumerate() {
            n += 1;
            let gid = n;
            let mut inner = Vec::new();
            for l in m.level_layers(level) {
                n += 1;
                inner.push(tile_layer(l, n));
            }
            if with_markers {
                n += 1;
                inner.push(obj_layer(level, n)?);
            }
            layers.push(obj(vec![
                ("id", gid.into()),
                ("name", format!("level {level}").into()),
                ("type", "group".into()),
                ("offsetx", 0.into()),
                ("offsety", (-(level as i64) * lh).into()),
                ("opacity", 1.into()),
                ("visible", true.into()),
                ("layers", Value::Array(inner)),
            ]));
        }
    }
    let tmj = obj(vec![
        ("type", "map".into()),
        ("version", "1.10".into()),
        ("tiledversion", "1.11.0".into()),
        ("orientation", orient.into()),
        ("renderorder", "right-down".into()),
        ("width", m.cols.into()),
        ("height", m.rows.into()),
        ("tilewidth", tw.into()),
        ("tileheight", th.into()),
        ("infinite", false.into()),
        ("nextlayerid", (n_layers + 1).into()),
        ("nextobjectid", next_object.into()),
        ("tilesets", Value::Array(vec![obj(vec![("firstgid", 1.into()), ("source", tsx_name.into())])])),
        ("layers", Value::Array(layers)),
    ]);
    Ok(TiledMap { tmx, tmj: dumps(&tmj, 1) })
}

/// Write the map as `.tmx` at `path` and `.tmj` next to it; returns both paths.
pub fn write_tmx(m: &Tilemap, ts: &Sprite, tsx_name: &str, path: &Path) -> Result<(PathBuf, PathBuf)> {
    let t = tmx_text(m, ts, tsx_name)?;
    write_text(path, &t.tmx)?;
    let json_path = path.with_extension("tmj");
    write_text(&json_path, &t.tmj)?;
    Ok((path.to_path_buf(), json_path))
}
