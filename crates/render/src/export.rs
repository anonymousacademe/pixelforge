//! Game export: a folder a game engine (the LÖVE runtime) loads without knowing pixelforge's
//! editing formats. `game.json` indexes everything; each map is one self-contained JSON file
//! (tiles, layer roles, collision, markers, the tileset's properties); tilesets and sprite sheets
//! are PNGs with JSON beside them. All paths inside are relative to `game.json`. The format is
//! described in docs/game-format.md.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use pixelforge_core::autotile::{roof_layers, tile_kind};
use pixelforge_core::mapedit::terrain_of;
use pixelforge_core::tiled::tile_properties;
use pixelforge_core::workspace::{self, DocKind};
use pixelforge_core::{Error, Orientation, Result, Sprite, Tilemap};
use serde_json::{Map, Value, json};

use crate::map::IsoGeom;
use crate::{Image, composite};

pub const GAME_FORMAT: &str = "pixelforge-game/1";
pub const MAP_FORMAT: &str = "pixelforge-runtime/1";
pub const SHEET_FORMAT: &str = "pixelforge-sheet/1";

/// Widest sprite sheet written; wider ones wrap (small GPUs can't load very wide textures).
const MAX_SHEET_W: usize = 2048;

/// Animations that play once instead of looping.
const ONE_SHOT: [&str; 6] = ["attack", "hurt", "die", "death", "cast", "open"];

/// Direction suffixes recognized in tag names (`walk_down`, `idle_se`).
const DIRS: [&str; 12] = ["up", "down", "left", "right", "n", "s", "e", "w", "ne", "nw", "se", "sw"];

#[derive(Debug, Default)]
pub struct Report {
    pub maps: usize,
    pub sprites: usize,
    pub tilesets: usize,
    /// Things the game will likely trip over (missing start point, doors to unknown maps, ...).
    pub warnings: Vec<String>,
}

/// What a map layer is for, so a game knows how to draw it. Top-down: `ground` (under everything),
/// `deco` (under characters), `above` (layers named "above" or "overhead": over characters),
/// `roof` (roof terrains: over characters, hidden when the player is under them). Isometric:
/// `ground`, `shadow`, `wall_w`, `wall_n`, `object`, `ceiling` (the last four are sorted with
/// characters per cell, back to front).
pub fn layer_role(m: &Tilemap, roofs: &HashSet<String>, name: &str) -> &'static str {
    if m.orientation == Orientation::Isometric {
        return match name {
            "west_wall" => "wall_w",
            "north_wall" => "wall_n",
            "object" => "object",
            "ceiling" => "ceiling",
            "shadow" => "shadow",
            _ => "ground",
        };
    }
    if roofs.contains(name) {
        "roof"
    } else {
        match name {
            "deco" => "deco",
            "above" | "overhead" => "above",
            _ => "ground",
        }
    }
}

/// Per-tile game properties: everything the Tiled export writes (kind, wall pieces, stairs, the
/// tileset's `tile_props`), plus `terrain` and a resolved `solid`.
///
/// A tile is solid if its `tile_props` say `solid: true` (or `passable: false`), else if its
/// terrain is marked solid in `terrain_props`, else (isometric only) if it is an object that isn't
/// stairs or a ladder. Wall-set pieces are never solid cells: walls block cell edges instead.
pub fn tile_table(ts: &Sprite) -> Result<BTreeMap<i64, Map<String, Value>>> {
    let mut out = tile_properties(ts)?;
    let terrain_solid: HashMap<&str, bool> = ts
        .extra
        .get("terrain_props")
        .and_then(Value::as_object)
        .map(|o| o.iter().map(|(k, v)| (k.as_str(), v["solid"].as_bool().unwrap_or(false))).collect())
        .unwrap_or_default();
    let walls: HashSet<i32> = ts.wall_sets.iter().flat_map(|w| w.tiles.values().copied()).collect();
    let iso = ts.iso_floor.is_some();
    for t in 0..ts.tile_count() as i32 {
        let p = out.entry(t as i64).or_default();
        if !p.contains_key("kind") {
            let k = tile_kind(ts, t)?;
            if k == "empty" {
                if p.is_empty() {
                    out.remove(&(t as i64));
                }
                continue;
            }
            p.insert("kind".into(), k.into());
        }
        let terrain = terrain_of(ts, t).map(|tr| tr.name.clone());
        let explicit = p.get("solid").and_then(Value::as_bool).or_else(|| p.get("passable").and_then(Value::as_bool).map(|b| !b));
        let solid = if walls.contains(&t) {
            false
        } else if let Some(b) = explicit {
            b
        } else if let Some(tr) = &terrain {
            terrain_solid.get(tr.as_str()).copied().unwrap_or(false)
        } else {
            iso && p.get("kind").and_then(Value::as_str) == Some("object") && !p.contains_key("climb")
        };
        p.insert("solid".into(), solid.into());
        if let Some(tr) = terrain {
            p.insert("terrain".into(), tr.into());
        }
    }
    Ok(out)
}

fn rel(path: &str) -> Value {
    Value::String(path.to_string())
}

/// One map as `pixelforge-runtime/1`. `tileset_image` is the tileset PNG's path relative to game.json.
pub fn export_map(m: &Tilemap, ts: &Sprite, tileset_image: &str) -> Result<Value> {
    let (tw, th, cols, _) = ts.tile_grid().ok_or_else(|| Error::Invalid(format!("{} is not a tileset", ts.name)))?;
    let tiles = tile_table(ts)?;
    let solid_tile = |t: i32| tiles.get(&(t as i64)).and_then(|p| p["solid"].as_bool()).unwrap_or(false);
    let roofs = roof_layers(ts);
    let iso = m.orientation == Orientation::Isometric;
    let wall_key: HashMap<i32, &str> =
        ts.wall_sets.iter().flat_map(|w| w.tiles.iter().map(|(k, &t)| (t, k.as_str()))).collect();
    let n = m.cols * m.rows;
    let mut levels = Vec::new();
    for lv in 0..m.level_count() {
        let layers = m.level_layers(lv);
        let mut solid = vec![0u8; n];
        let mut floor = vec![0u8; n];
        let mut edges = Vec::new();
        let mut out_layers = Vec::new();
        for l in layers {
            let role = layer_role(m, &roofs, &l.name);
            out_layers.push(json!({"name": l.name, "role": role, "visible": l.visible, "data": l.cells}));
            if !l.visible {
                continue;
            }
            for (i, &t) in l.cells.iter().enumerate() {
                if t < 0 {
                    continue;
                }
                if role == "ground" {
                    floor[i] = 1;
                }
                if !matches!(role, "roof" | "above" | "ceiling" | "shadow") && solid_tile(t) {
                    solid[i] = 1;
                }
                if let ("wall_w" | "wall_n", Some(key)) = (role, wall_key.get(&t)) {
                    let mut parts = key.split(':');
                    let (side, kind) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
                    if side != "west" && side != "north" {
                        continue; // corner posts, slab edges
                    }
                    let kind = if kind == "straight" { "wall" } else { kind };
                    let door = kind.contains("door");
                    edges.push(json!({
                        "x": i % m.cols, "y": i / m.cols, "side": if side == "west" { "w" } else { "n" }, "kind": kind,
                        "blocks_move": !door, "blocks_sight": !door && kind != "window" && !kind.starts_with("low"),
                    }));
                }
            }
        }
        let mut level = json!({"index": lv, "layers": out_layers, "solid": solid});
        if iso {
            level["floor"] = json!(floor);
            level["edges"] = json!(edges);
        }
        levels.push(level);
    }
    let iso_block = if iso {
        let g = IsoGeom::new(m, ts).ok_or_else(|| Error::Invalid("isometric map needs an isometric tileset".into()))?;
        json!({
            "floor": [g.floor_w, g.floor_h], "level_height": g.level_h, "origin": [g.origin.0, g.origin.1],
            "image_size": [g.size.0, g.size.1],
            "note": "tile image top-left of cell (x, y) on level l: origin.x + (x - y) * floor_w / 2, origin.y + (x + y) * floor_h / 2 - (tile_h - floor_h) - l * level_height",
        })
    } else {
        Value::Null
    };
    let tile_json: Map<String, Value> = tiles.into_iter().map(|(k, v)| (k.to_string(), Value::Object(v))).collect();
    Ok(json!({
        "format": MAP_FORMAT,
        "name": m.name,
        "orientation": if iso { "isometric" } else { "orthogonal" },
        "units": "cells",
        "size": [m.cols, m.rows],
        "tile": [tw, th],
        "iso": iso_block,
        "tileset": {"name": ts.name, "image": rel(tileset_image), "columns": cols, "count": ts.tile_count(), "tiles": tile_json},
        "props": m.extra.get("props").cloned().unwrap_or_else(|| json!({})),
        "levels": levels,
        "markers": m.markers,
    }))
}

/// Ground point of a sprite: a slice named pivot/origin/anchor (its pivot, or a 1x1 slice's
/// pixel), else the bottom center.
fn anchor(s: &Sprite) -> [f64; 2] {
    let slices = s.extra.get("slices").and_then(Value::as_array);
    for want in ["pivot", "origin", "anchor"] {
        let Some(sl) = slices.and_then(|v| v.iter().find(|sl| sl["name"] == want)) else { continue };
        let Some(k) = sl["keys"].as_array().and_then(|k| k.first()) else { continue };
        let f = |key: &str| k[key].as_f64().unwrap_or(0.0);
        if let Some(p) = k["pivot"].as_array() {
            return [f("x") + p[0].as_f64().unwrap_or(0.0), f("y") + p[1].as_f64().unwrap_or(0.0)];
        }
        return [f("x") + f("w") / 2.0, f("y") + f("h") / 2.0];
    }
    [s.width as f64 / 2.0, s.height as f64]
}

/// Animation name and direction from a tag name: `walk_down` → (walk, down), `idle` → (idle, none).
pub fn split_tag(name: &str) -> (&str, Option<&str>) {
    match name.rsplit_once('_') {
        Some((anim, dir)) if DIRS.contains(&dir) && !anim.is_empty() => (anim, Some(dir)),
        _ => (name, None),
    }
}

/// A sprite as a sheet image (frames left to right, wrapping at 2048 px) and its JSON.
/// `image` is the PNG's path relative to game.json.
pub fn export_sheet(s: &Sprite, image: &str) -> (Image, Value) {
    let (w, h, n) = (s.width.max(1), s.height.max(1), s.frame_count().max(1));
    let columns = (MAX_SHEET_W / w).clamp(1, n);
    let rows = n.div_ceil(columns);
    let mut sheet = Image::new(columns * w, rows * h);
    let mut frames = Vec::new();
    for f in 0..n {
        let (x, y) = ((f % columns) * w, (f / columns) * h);
        sheet.alpha_composite(&composite(s, f, None), x as i64, y as i64);
        frames.push(json!({"x": x, "y": y, "w": w, "h": h, "duration": s.durations.get(f).copied().unwrap_or(100)}));
    }
    let mut anims = Map::new();
    let anim = |name: &str, from: usize, to: usize, mode: &str| {
        let (base, dir) = split_tag(name);
        json!({"from": from, "to": to, "mode": mode, "loop": !ONE_SHOT.contains(&base), "anim": base, "dir": dir})
    };
    for t in &s.tags {
        anims.insert(t.name.clone(), anim(&t.name, t.start, t.end.min(n - 1), &t.direction));
    }
    if anims.is_empty() {
        anims.insert("idle".into(), anim("idle", 0, n - 1, "forward"));
    }
    let mut boxes = Map::new();
    for sl in s.extra.get("slices").and_then(Value::as_array).into_iter().flatten() {
        if let (Some(name), Some(k)) = (sl["name"].as_str(), sl["keys"].as_array().and_then(|k| k.first())) {
            boxes.insert(name.into(), json!({"x": k["x"], "y": k["y"], "w": k["w"], "h": k["h"]}));
        }
    }
    let json = json!({
        "format": SHEET_FORMAT, "name": s.name, "image": rel(image), "frame": [w, h], "columns": columns, "count": n,
        "frames": frames, "anims": anims, "anchor": anchor(s), "boxes": boxes,
    });
    (sheet, json)
}

fn write_json(path: &Path, v: &Value) -> Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(path, serde_json::to_string_pretty(v)?)?;
    Ok(())
}

fn write_png(path: &Path, img: &Image) -> Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    Ok(img.save_png(path)?)
}

fn str_prop<'a>(k: &'a Value, key: &str) -> Option<&'a str> {
    k["props"][key].as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// Export a whole workspace folder into `out`: game.json, maps/, tilesets/, sprites/.
/// Files already in `out` that aren't rewritten are left alone.
pub fn export_workspace(dir: &Path, out: &Path) -> Result<Report> {
    let docs = workspace::scan(dir);
    let mut report = Report::default();
    let mut sprites = Map::new();
    let mut maps_index = Map::new();
    let mut tilesets: BTreeMap<String, Sprite> = BTreeMap::new();
    let mut sprite_names = HashSet::new();
    for d in docs.iter().filter(|d| d.kind == DocKind::Sprite) {
        let s = Sprite::load(&d.path)?;
        if s.extra.get("reference").and_then(Value::as_bool) == Some(true) {
            continue; // reference images aren't game art
        }
        if s.tile_size.is_some() {
            tilesets.insert(d.name.clone(), s);
            continue;
        }
        let (img, mut json) = export_sheet(&s, &format!("sprites/{}.png", d.name));
        json["name"] = d.name.clone().into();
        write_png(&out.join("sprites").join(format!("{}.png", d.name)), &img)?;
        write_json(&out.join("sprites").join(format!("{}.json", d.name)), &json)?;
        sprites.insert(d.name.clone(), rel(&format!("sprites/{}.json", d.name)));
        sprite_names.insert(d.name.clone());
        report.sprites += 1;
    }
    let mut maps: Vec<(String, Tilemap)> = Vec::new();
    for d in docs.iter().filter(|d| d.kind == DocKind::Map) {
        maps.push((d.name.clone(), Tilemap::load(&d.path)?));
    }
    let mut used_tilesets = HashSet::new();
    for (name, m) in &maps {
        let Some(ts) = tilesets.get(&m.tileset) else {
            report.warnings.push(format!("Map {name}: tileset {} not found; map skipped", m.tileset));
            continue;
        };
        let image = format!("tilesets/{}.png", m.tileset);
        let v = export_map(m, ts, &image)?;
        write_json(&out.join("maps").join(format!("{name}.json")), &v)?;
        maps_index.insert(name.clone(), rel(&format!("maps/{name}.json")));
        used_tilesets.insert(m.tileset.clone());
        report.maps += 1;
    }
    for name in &used_tilesets {
        let ts = &tilesets[name];
        write_png(&out.join("tilesets").join(format!("{name}.png")), &composite(ts, 0, None))?;
        report.tilesets += 1;
        let table = tile_table(ts)?;
        if !table.values().any(|p| p["solid"] == true) && ts.wall_sets.is_empty() {
            report.warnings.push(format!(
                "Tileset {name}: nothing blocks movement. Mark solid tiles and terrains (water, rocks, trees) in the tileset's Game properties."
            ));
        }
        if table.values().any(|p| p.contains_key("climb")) {
            report.warnings.push(format!("Tileset {name}: stairs and ladders are exported as tile properties only (no level links yet)."));
        }
    }
    let start = check_markers(&maps, &sprite_names, &mut report.warnings);
    let mut tileset_list: Vec<&String> = used_tilesets.iter().collect();
    tileset_list.sort();
    let game = json!({
        "format": GAME_FORMAT,
        "maps": maps_index,
        "sprites": sprites,
        "tilesets": tileset_list.iter().map(|n| format!("tilesets/{n}.png")).collect::<Vec<_>>(),
        "start": start,
    });
    write_json(&out.join("game.json"), &game)?;
    Ok(report)
}

/// Check the RPG marker conventions (docs/game-format.md) and find the start point: a `spawn`
/// marker named "start" (or with `start = true`).
fn check_markers(maps: &[(String, Tilemap)], sprites: &HashSet<String>, warn: &mut Vec<String>) -> Value {
    let names: HashMap<&str, HashSet<&str>> =
        maps.iter().map(|(n, m)| (n.as_str(), m.markers.iter().filter_map(|k| k["name"].as_str()).collect())).collect();
    let mut start = Value::Null;
    for (map, m) in maps {
        for k in &m.markers {
            let name = k["name"].as_str().unwrap_or("?");
            let at = format!("Map {map}, marker \"{name}\"");
            match k["type"].as_str().unwrap_or("") {
                "spawn" => {
                    if (name.eq_ignore_ascii_case("start") || k["props"]["start"] == true) && start.is_null() {
                        start = json!({"map": map, "marker": name});
                    }
                }
                "door" | "warp" => match str_prop(k, "to_map") {
                    None => warn.push(format!("{at}: a door needs to_map = <map name> (and to = <marker there>)")),
                    Some(to) if !names.contains_key(to) => warn.push(format!("{at}: to_map {to} is not a map")),
                    Some(to) => {
                        if let Some(target) = str_prop(k, "to")
                            && !names[to].contains(target)
                        {
                            warn.push(format!("{at}: map {to} has no marker \"{target}\""));
                        }
                    }
                },
                "npc" | "enemy" => {
                    if let Some(sp) = str_prop(k, "sprite")
                        && !sprites.contains(sp)
                    {
                        warn.push(format!("{at}: sprite {sp} not found"));
                    }
                }
                "encounter" => {
                    if k["shape"] != "rect" {
                        warn.push(format!("{at}: an encounter zone should be a box"));
                    }
                    for e in str_prop(k, "enemies").unwrap_or("").split(',').map(str::trim).filter(|e| !e.is_empty()) {
                        if !sprites.contains(e) {
                            warn.push(format!("{at}: enemy sprite {e} not found"));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if start.is_null() && !maps.is_empty() {
        warn.push("No start point: add a spawn marker named \"start\" where the game begins.".into());
    }
    start
}
