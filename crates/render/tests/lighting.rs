//! Goldens for markers, units, shadows and lighting (tests/golden_lighting, made by
//! reference/golden_lighting.py).

use std::path::{Path, PathBuf};

use std::collections::HashSet;

use pixelforge_core::markers::{cell_px, make_marker, marker_color, parse_color};
use pixelforge_core::{Sprite, Tilemap, workspace};
use pixelforge_render::lighting::{PlacedUnit, apply_light, bake_shadows, shadow_offsets};
use pixelforge_render::markers::draw_markers;
use pixelforge_render::{Image, RenderOptions, composite, draw, render_map};
use serde_json::{Value, json};

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden_lighting")
}

fn read_json(name: &str) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(golden().join(name)).unwrap()).unwrap()
}

#[test]
fn pillow_primitives_match() {
    let cases = read_json("primitives.json");
    let mut bad = Vec::new();
    for (n, c) in cases.as_array().unwrap().iter().enumerate() {
        let kind = c["kind"].as_str().unwrap();
        let pts: Vec<(f64, f64)> = c["pts"].as_array().unwrap().iter().map(|p| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap())).collect();
        let (w, h) = (c["w"].as_u64().unwrap() as usize, c["h"].as_u64().unwrap() as usize);
        let mut im = Image::new(w, h);
        match kind {
            "fill" => draw::polygon_fill(&mut im, &pts, [255, 0, 0, 255]),
            "outline" => draw::polygon_outline(&mut im, &pts, [255, 0, 0, 255]),
            "both" => {
                draw::polygon_fill(&mut im, &pts, [255, 0, 0, 90]);
                draw::polygon_outline(&mut im, &pts, [0, 0, 0, 255]);
            }
            _ => draw::line(&mut im, &pts, c["width"].as_i64().unwrap() as i32, [255, 0, 0, 255]),
        }
        let mut want = Image::new(w, h);
        for p in c["lit"].as_array().unwrap() {
            let ink = [[255, 0, 0, 255], [255, 0, 0, 90], [0, 0, 0, 255]][p[2].as_u64().unwrap() as usize];
            want.put(p[0].as_u64().unwrap() as usize, p[1].as_u64().unwrap() as usize, ink);
        }
        if im != want {
            let diff = (0..w * h).filter(|&i| im.data[i * 4..i * 4 + 4] != want.data[i * 4..i * 4 + 4]).count();
            bad.push(format!("case {n} {kind} {pts:?}: {diff} px"));
        }
    }
    assert!(bad.is_empty(), "{} of {} differ:\n{}", bad.len(), cases.as_array().unwrap().len(), bad[..bad.len().min(10)].join("\n"));
}

fn art() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/art")
}

fn png(name: &str) -> Image {
    Image::load_png(&golden().join(name)).unwrap()
}

fn map_named(name: &str) -> Tilemap {
    workspace::load_map(&art(), name).unwrap()
}

fn golden_map(file: &str) -> Tilemap {
    Tilemap::from_json(read_json(file)).unwrap()
}

fn same(got: &Image, want: &Image, what: &str) {
    assert_eq!((got.width, got.height), (want.width, want.height), "{what}: size");
    let bad: Vec<usize> = (0..got.width * got.height).filter(|&i| got.data[i * 4..i * 4 + 4] != want.data[i * 4..i * 4 + 4]).collect();
    if let Some(&i) = bad.first() {
        let (x, y) = (i % got.width, i / got.width);
        panic!("{what}: {} pixels differ, first at ({x}, {y}): {:?} vs {:?}", bad.len(), got.pixel(x, y), want.pixel(x, y));
    }
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

#[test]
fn make_marker_matches() {
    let m = map_named("base");
    for c in read_json("helpers.json")["markers"].as_array().unwrap() {
        let a = &c["args"];
        let pts: Option<Vec<[f64; 2]>> = a.get("points").map(|p| p.as_array().unwrap().iter().map(|q| [f(&q[0]), f(&q[1])]).collect());
        let got = make_marker(
            &m,
            a["id"].as_i64().unwrap(),
            a["name"].as_str().unwrap(),
            a["type"].as_str().unwrap(),
            a["shape"].as_str().unwrap(),
            a["level"].as_i64().unwrap(),
            a.get("x").map_or(0.0, f),
            a.get("y").map_or(0.0, f),
            a.get("w").map_or(1.0, f),
            a.get("h").map_or(1.0, f),
            pts.as_deref(),
            a.get("props").and_then(Value::as_object),
        );
        if c["marker"].is_null() {
            assert!(got.is_err(), "{a} should be rejected");
        } else {
            assert_eq!(got.unwrap().to_string(), c["marker"].to_string(), "{a}");
        }
    }
}

#[test]
fn colors_cell_px_parse_and_shadow_offsets_match() {
    let h = read_json("helpers.json");
    for (t, c) in h["colors"].as_object().unwrap() {
        let want: Vec<u8> = c.as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u8).collect();
        assert_eq!(marker_color(t).to_vec(), want, "marker_color({t:?})");
    }
    let (iso, its) = (map_named("base"), workspace::load_sprite(&art(), "iso_base").unwrap());
    let (flat, fts) = (map_named("Meadow"), workspace::load_sprite(&art(), "grass_tiles").unwrap());
    for p in h["cell_px"].as_array().unwrap() {
        let (m, ts) = if p["map"] == "iso" { (&iso, &its) } else { (&flat, &fts) };
        let (x, y) = cell_px(m, ts, f(&p["gx"]), f(&p["gy"]), p["level"].as_u64().unwrap() as usize);
        assert_eq!([x, y], [f(&p["px"][0]), f(&p["px"][1])], "cell_px {p}");
    }
    for p in h["parse_color"].as_array().unwrap() {
        let got = parse_color(if p["in"].is_null() { None } else { Some(&p["in"]) }, "#ffd890");
        let want: Vec<u8> = p["out"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u8).collect();
        assert_eq!(got.to_vec(), want, "parse_color({})", p["in"]);
    }
    let sheet = composite(&its, 0, None);
    let (tw, th, _, _) = its.tile_grid().unwrap();
    for (t, want) in h["shadow_offsets"].as_object().unwrap() {
        let (ox, oy) = its.tile_origin(t.parse().unwrap()).unwrap();
        let got: Vec<Vec<i64>> = shadow_offsets(&sheet.crop(ox, oy, tw, th)).into_iter().map(|(x, y)| vec![x, y]).collect();
        assert_eq!(json!(got), *want, "shadow_offsets tile {t}");
    }
}

#[test]
fn draw_markers_matches() {
    for c in read_json("markers_manifest.json").as_array().unwrap() {
        let m = golden_map(c["map"].as_str().unwrap());
        let ts = workspace::load_sprite(&art(), c["tileset"].as_str().unwrap()).unwrap();
        let want = png(c["file"].as_str().unwrap());
        let mut img = Image::new(want.width, want.height);
        draw_markers(&mut img, &m, &ts, c["scale"].as_u64().unwrap() as usize, c["top_level"].as_u64().map(|t| t as usize));
        same(&img, &want, c["file"].as_str().unwrap());
    }
}

#[test]
fn render_map_shadows_lighting_units_match() {
    let hero = png("unit_hero.png");
    for c in read_json("render_manifest.json").as_array().unwrap() {
        let m = match c["map"].as_str().unwrap() {
            "base" => map_named("base"),
            file => golden_map(file),
        };
        let ts = workspace::load_sprite(&art(), "iso_base").unwrap();
        let o = &c["opts"];
        let units = c["units"]
            .as_array()
            .unwrap()
            .iter()
            .map(|u| PlacedUnit {
                image: hero.clone(),
                pivot: (u["pivot"][0].as_i64().unwrap(), u["pivot"][1].as_i64().unwrap()),
                x: u["x"].as_u64().unwrap() as usize,
                y: u["y"].as_u64().unwrap() as usize,
                level: u["level"].as_u64().unwrap() as usize,
            })
            .collect();
        let opts = RenderOptions {
            top_level: o["top_level"].as_u64().map(|t| t as usize),
            shadows: o["shadows"].as_bool().unwrap_or(false),
            lighting: o["lighting"].as_bool().unwrap_or(false),
            indoor: o["indoor"].as_f64().unwrap_or(0.25),
            units,
            ..Default::default()
        };
        let file = c["file"].as_str().unwrap();
        same(&render_map(&m, &ts, &opts), &png(file), file);
    }
}

#[test]
fn apply_light_matches() {
    let noise = png("noise.png");
    for c in read_json("light_manifest.json").as_array().unwrap() {
        let a = c["args"].as_array().unwrap();
        let color = [a[5][0].as_u64().unwrap() as u8, a[5][1].as_u64().unwrap() as u8, a[5][2].as_u64().unwrap() as u8];
        let mut img = noise.clone();
        apply_light(&mut img, f(&a[0]), f(&a[1]), a[2].as_u64().unwrap() as usize, a[3].as_u64().unwrap() as usize, f(&a[4]), color, f(&a[6]));
        same(&img, &png(c["file"].as_str().unwrap()), c["file"].as_str().unwrap());
    }
}

#[test]
fn bake_shadows_matches() {
    let all = read_json("bake.json");
    let original = workspace::load_sprite(&art(), "iso_base").unwrap();
    for (name, steps) in all.as_object().unwrap() {
        let mut m = map_named("base");
        let mut ts = workspace::load_sprite(&art(), "iso_base").unwrap();
        for (n, st) in steps.as_array().unwrap().iter().enumerate() {
            let step = &st["step"];
            let what = format!("{name} step {n}");
            if step["clear_shadow"].as_bool() == Some(true) {
                for lv in 0..m.level_count() {
                    let layers = if lv == 0 { &mut m.layers } else { &mut m.levels[lv - 1] };
                    for l in layers.iter_mut().filter(|l| l.name == "shadow") {
                        l.cells.fill(-1);
                    }
                }
            }
            for o in step["ops"].as_array().unwrap_or(&vec![]) {
                let lv = o["level"].as_u64().unwrap() as usize;
                let cols = m.cols;
                let layers = if lv == 0 { &mut m.layers } else { &mut m.levels[lv - 1] };
                let l = layers.iter_mut().find(|l| l.name == o["layer"].as_str().unwrap()).unwrap();
                l.cells[o["y"].as_u64().unwrap() as usize * cols + o["x"].as_u64().unwrap() as usize] = o["v"].as_i64().unwrap() as i32;
            }
            let keep: HashSet<i32> = step["keep"].as_array().unwrap_or(&vec![]).iter().map(|v| v.as_i64().unwrap() as i32).collect();
            let r = bake_shadows(&mut m, &mut ts, step["level"].as_u64().map(|l| l as usize), &keep).unwrap();
            assert_eq!(json!([r.0, r.1]), st["result"], "{what}: result");
            let want = &st["ts"];
            let tj = ts.to_json();
            assert_eq!((ts.width, ts.height), (want["width"].as_u64().unwrap() as usize, want["height"].as_u64().unwrap() as usize), "{what}: size");
            assert_eq!(tj["palette"], want["palette"], "{what}: palette");
            assert_eq!(tj["tile_kinds"], want["tile_kinds"], "{what}: tile_kinds");
            assert_eq!(ts.extra["tile_props"], want["tile_props"], "{what}: tile_props");
            assert_eq!(ts.tile_count() as u64, want["tile_count"].as_u64().unwrap());
            let (tw, th, _, _) = ts.tile_grid().unwrap();
            let pool: HashSet<usize> = want["shadow_tiles"].as_object().unwrap().keys().map(|k| k.parse().unwrap()).collect();
            let mut shadow = serde_json::Map::new();
            for t in 0..ts.tile_count() {
                let (ox, oy) = ts.tile_origin(t).unwrap();
                let px = |x: usize, y: usize| ts.cels[0][0].pixels[(oy + y) * ts.width + ox + x];
                if pool.contains(&t) {
                    let v: Vec<Value> = (0..tw).flat_map(|x| (0..th).map(move |y| (x, y))).filter(|&(x, y)| px(x, y) != 0).map(|(x, y)| json!([x, y, px(x, y)])).collect();
                    shadow.insert(t.to_string(), Value::Array(v));
                } else if oy + th <= original.height {
                    // Every other tile of the original sheet is untouched.
                    for y in 0..th {
                        for x in 0..tw {
                            assert_eq!(px(x, y), original.cels[0][0].pixels[(oy + y) * original.width + ox + x], "{what}: tile {t} changed");
                        }
                    }
                }
            }
            // Python hands out new shadow tiles in set-iteration order for shapes whose first
            // pixel ties; we use a fixed order. So compare the pictures, not their tile numbers.
            let pictures = |o: &serde_json::Map<String, Value>| {
                let mut v: Vec<String> = o.values().map(Value::to_string).collect();
                v.sort();
                v
            };
            assert_eq!(pictures(&shadow), pictures(want["shadow_tiles"].as_object().unwrap()), "{what}: shadow tile pictures");
            let canon = |mut map: Value, tiles: &serde_json::Map<String, Value>| {
                let obj = map.as_object_mut().unwrap();
                let mut layers: Vec<&mut Value> = Vec::new();
                for (k, v) in obj.iter_mut() {
                    match k.as_str() {
                        "layers" => layers.extend(v.as_array_mut().unwrap().iter_mut()),
                        "levels" => v.as_array_mut().unwrap().iter_mut().for_each(|lv| layers.extend(lv.as_array_mut().unwrap().iter_mut())),
                        _ => {}
                    }
                }
                for l in layers {
                    for row in l["cells"].as_array_mut().unwrap() {
                        let swapped: Vec<String> = row
                            .as_str()
                            .unwrap()
                            .split(' ')
                            .map(|c| tiles.get(c).map_or(c.to_string(), |pic| pic.to_string().replace(' ', "")))
                            .collect();
                        *row = Value::String(swapped.join(" "));
                    }
                }
                map
            };
            let wanted_tiles = want["shadow_tiles"].as_object().unwrap();
            assert_eq!(canon(m.to_json(), &shadow), canon(st["map"].clone(), wanted_tiles), "{what}: map");
        }
    }
    let flat = workspace::load_map(&art(), "Meadow").unwrap();
    let mut flat = flat;
    let mut gts = workspace::load_sprite(&art(), "grass_tiles").unwrap();
    assert!(bake_shadows(&mut flat, &mut gts, None, &HashSet::new()).is_err());
    let _ = Sprite::load;
}
