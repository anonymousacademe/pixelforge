//! iso geometry and wall sets must match the Python version exactly
//! (tests/golden_walls, made by reference/golden_walls.py).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use pixelforge_core::iso::{self, FaceColors, IsoBox, Opening, PaintOptions, Texture, Textures};
use pixelforge_core::ops::Canvas;
use pixelforge_core::{Sprite, Tilemap, walls};
use serde_json::Value;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn golden(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(root().join("tests/golden_walls").join(name)).unwrap()).unwrap()
}

fn int(v: &Value) -> i64 {
    v.as_i64().unwrap()
}

fn ib(v: &Value) -> IsoBox {
    let a: Vec<i64> = v.as_array().unwrap().iter().map(int).collect();
    IsoBox::new(a[0], a[1], a[2], a[3], a[4])
}

fn bv(b: &IsoBox) -> Value {
    serde_json::json!([b.x, b.y, b.a, b.b, b.h])
}

const DIGITS: &str = "0123456789abcdefghijklmnopqrstuvwxyz";

fn decode(rows: &Value) -> Vec<u8> {
    rows.as_array().unwrap().iter().flat_map(|r| r.as_str().unwrap().chars().map(|c| DIGITS.find(c).unwrap() as u8)).collect()
}

fn opt_u8(v: &Value) -> Option<u8> {
    v.as_u64().map(|i| i as u8)
}

fn colors(v: &Value) -> FaceColors {
    FaceColors { top: opt_u8(&v["top"]).unwrap(), left: opt_u8(&v["left"]), right: opt_u8(&v["right"]) }
}

fn textures(v: &Value) -> Textures {
    let tex = |f: &str| -> Option<Texture> {
        let t = v.get(f).filter(|t| !t.is_null())?;
        Some(Texture { pattern: t["pattern"].as_str().unwrap().parse().unwrap(), line: opt_u8(&t["line"]).unwrap(), accent: opt_u8(&t["accent"]) })
    };
    Textures { top: tex("top"), left: tex("left"), right: tex("right") }
}

fn points(v: &Value) -> Vec<iso::Point> {
    v.as_array().unwrap().iter().map(|p| (int(&p[0]), int(&p[1]))).collect()
}

#[test]
fn shapes_match() {
    let g = golden("iso.json");
    for c in g["shapes"].as_array().unwrap() {
        let (fw, fh, th) = (int(&c["fw"]), int(&c["fh"]), int(&c["th"]));
        assert_eq!(bv(&iso::floor_box(fw, fh, th, 3, 5)), c["floor_box"]);
        for side in ["west", "north"] {
            assert_eq!(bv(&iso::wall_box(side.parse().unwrap(), fw, fh, th, 20, 3, 7, 2)), c["wall_box"][side]);
        }
        let want: HashSet<_> = points(&c["diamond"]).into_iter().collect();
        assert_eq!(iso::diamond_mask(fw, fh, th), want, "diamond {fw}x{fh}/{th}");
        let q: String = (0..th)
            .flat_map(|y| (0..fw).map(move |x| (x, y)))
            .map(|(x, y)| match iso::quadrant_of(x, y, fw, fh, th) {
                iso::Quadrant::TL => '0',
                iso::Quadrant::TR => '1',
                iso::Quadrant::BL => '2',
                iso::Quadrant::BR => '3',
            })
            .collect();
        assert_eq!(q, c["quadrants"].as_str().unwrap(), "quadrants {fw}x{fh}/{th}");
        for s in c["uv"].as_array().unwrap() {
            let (u, v) = iso::grid_uv(int(&s[0]), int(&s[1]), fw, fh, th);
            assert_eq!((u, v), (s[2].as_f64().unwrap(), s[3].as_f64().unwrap()));
        }
    }
}

#[test]
fn raster_matches() {
    let g = golden("iso.json");
    for c in g["raster"].as_array().unwrap() {
        assert_eq!(iso::raster(&points(&c["poly"])), points(&c["pixels"]), "poly {}", c["poly"]);
    }
}

#[test]
fn patterns_and_face_coords_match() {
    let g = golden("iso.json");
    for c in g["pattern"].as_array().unwrap() {
        let kind: iso::Pattern = c["kind"].as_str().unwrap().parse().unwrap();
        let scale = int(&c["scale"]);
        for s in c["samples"].as_array().unwrap() {
            let (sv, vv) = (s[0].as_f64().unwrap(), s[1].as_f64().unwrap());
            assert_eq!(iso::pattern(kind, sv, vv, scale) as i64, int(&s[2]), "{kind:?} scale {scale} at ({sv}, {vv})");
        }
    }
    assert!("bricks".parse::<iso::Pattern>().is_err());
    for c in g["face_coords"].as_array().unwrap() {
        let b = ib(&c["box"]);
        let face: iso::Face = c["face"].as_str().unwrap().parse().unwrap();
        for s in c["samples"].as_array().unwrap() {
            let got = iso::face_coords(&b, face, int(&s[0]), int(&s[1]));
            assert_eq!(got, (s[2].as_f64().unwrap(), s[3].as_f64().unwrap()), "{b:?} {face:?}");
        }
    }
}

#[test]
fn paint_boxes_matches() {
    let g = golden("iso.json");
    let cases = g["paint"].as_array().unwrap();
    for (n, c) in cases.iter().enumerate() {
        let (w, h) = (c["w"].as_u64().unwrap() as usize, c["h"].as_u64().unwrap() as usize);
        let mut px = vec![0u8; w * h];
        let boxes: Vec<IsoBox> = c["boxes"].as_array().unwrap().iter().map(ib).collect();
        let opts = PaintOptions {
            outline: opt_u8(&c["outline"]),
            highlight: opt_u8(&c["highlight"]),
            textures: textures(&c["textures"]),
            scale: int(&c["scale"]),
            tex_box: (!c["tex_box"].is_null()).then(|| ib(&c["tex_box"])),
            context: c["context"].as_array().unwrap().iter().map(|p| (p[0].as_u64().unwrap() as usize, ib(&p[1]))).collect(),
            soft_base: c["soft_base"].as_bool().unwrap(),
        };
        let count = iso::paint_boxes(&mut Canvas::new(w, &mut px), &boxes, &colors(&c["colors"]), &opts);
        assert_eq!(count as i64, int(&c["count"]), "case {n}: count");
        assert!(px == decode(&c["cel"]), "case {n}: pixels differ ({c})");
    }
    // paint_box is paint_boxes on one box: the last cases were made with it.
    let c = &cases[cases.len() - 1];
    let mut px = vec![0u8; 56 * 56];
    let n = iso::paint_box(&mut Canvas::new(56, &mut px), ib(&c["boxes"][0]), &colors(&c["colors"]), Some(1), Some(9), &textures(&c["textures"]), 1);
    assert_eq!(n as i64, int(&c["count"]));
    assert!(px == decode(&c["cel"]));
}

#[test]
fn segments_stairs_ladders_lines_match() {
    let g = golden("iso.json");
    for c in g["segments"].as_array().unwrap() {
        let ops: Vec<Opening> = c["openings"].as_array().unwrap().iter().map(|o| Opening::from_json(o).unwrap()).collect();
        let got = iso::wall_segments(&ib(&c["wall"]), c["side"].as_str().unwrap().parse().unwrap(), &ops);
        match &c["result"] {
            Value::Null => assert!(got.is_err(), "{c}"),
            want => assert_eq!(Value::Array(got.unwrap().iter().map(bv).collect()), *want, "{c}"),
        }
    }
    for c in g["stairs"].as_array().unwrap() {
        let got = iso::stair_boxes(&ib(&c["floor"]), c["dir"].as_str().unwrap().parse().unwrap(), int(&c["z0"]), int(&c["steps"]), int(&c["step_h"]));
        assert_eq!(Value::Array(got.iter().map(bv).collect()), c["result"], "{c}");
    }
    for c in g["ladders"].as_array().unwrap() {
        let got = iso::ladder_boxes(&ib(&c["floor"]), c["side"].as_str().unwrap().parse().unwrap(), int(&c["height"]), int(&c["gap"]), int(&c["every"])).unwrap();
        assert_eq!(Value::Array(got.iter().map(bv).collect()), c["result"], "{c}");
    }
    for c in g["lines"].as_array().unwrap() {
        let mut px = vec![0u8; 24 * 20];
        let n = iso::line(&mut Canvas::new(24, &mut px), int(&c["x"]), int(&c["y"]), int(&c["length"]), c["dir"].as_str().unwrap().parse().unwrap(), 5);
        assert_eq!(n as i64, int(&c["count"]), "{c}");
        assert!(px == decode(&c["cel"]), "{c}");
    }
}

/// The expected sprite: the input with the changed cel rows applied.
fn expected_sprite(input: &Value, expected: &Value) -> Sprite {
    let mut want = expected.clone();
    let cels: Vec<Value> = expected["cels"]
        .as_array()
        .unwrap()
        .iter()
        .zip(input["cels"].as_array().unwrap())
        .map(|(e, old)| {
            let mut rows: Vec<Value> = old.as_array().unwrap().clone();
            rows.resize(e["height"].as_u64().unwrap() as usize, Value::Null);
            for (y, r) in e["changed"].as_object().unwrap() {
                rows[y.parse::<usize>().unwrap()] = r.clone();
            }
            Value::Array(rows)
        })
        .collect();
    want["cels"] = Value::Array(cels);
    Sprite::from_json(want).unwrap()
}

#[test]
fn generate_wall_set_matches() {
    let g = golden("wallsets.json");
    for c in g.as_array().unwrap() {
        let label = c["label"].as_str().unwrap();
        let input: Value = match c["fixture"].as_str() {
            Some(f) => serde_json::from_str(&std::fs::read_to_string(root().join(format!("tests/fixtures/art/{f}.json"))).unwrap()).unwrap(),
            None => c["input"].clone(),
        };
        let mut s = Sprite::from_json(input.clone()).unwrap();
        walls::generate_wall_set(
            &mut s,
            c["name"].as_str().unwrap(),
            c["style"].as_object().unwrap().clone(),
            &colors(&c["colors"]),
            opt_u8(&c["outline"]),
            opt_u8(&c["highlight"]),
            &textures(&c["textures"]),
        )
        .unwrap();
        let want = expected_sprite(&input, &c["expected"]);
        assert_eq!((s.width, s.height), (want.width, want.height), "{label}: size");
        for (li, (a, b)) in s.cels.iter().zip(&want.cels).enumerate() {
            for (f, (a, b)) in a.iter().zip(b).enumerate() {
                if let Some(i) = (0..a.pixels.len()).find(|&i| a.pixels[i] != b.pixels[i]) {
                    let bad = (0..a.pixels.len()).filter(|&i| a.pixels[i] != b.pixels[i]).count();
                    panic!("{label}: layer {li} frame {f}: {bad} pixels differ, first at ({}, {})", i % s.width, i / s.width);
                }
            }
        }
        assert_eq!(s.wall_sets, want.wall_sets, "{label}: wall sets");
        assert_eq!(s.tile_kinds, want.tile_kinds, "{label}: tile kinds");
        assert_eq!(s.to_json(), want.to_json(), "{label}: sprite JSON");
    }
}

fn cells_json(layers: &[pixelforge_core::MapLayer]) -> Value {
    Value::Array(layers.iter().map(|l| serde_json::json!({"name": l.name, "cells": l.cells})).collect())
}

#[test]
fn map_wall_functions_match() {
    let ts = Sprite::load(&root().join("tests/fixtures/art/iso_base.json")).unwrap();
    let ws = &ts.wall_sets[0];
    let g = golden("maps.json");
    for c in g.as_array().unwrap() {
        let m = Tilemap::from_json(c["map"].clone()).unwrap();
        for lc in c["levels"].as_array().unwrap() {
            let level = lc["level"].as_u64().unwrap() as usize;
            let what = format!("map {} level {level}", m.name);
            let mut inside: Vec<_> = walls::interior_cells(&m, &ts, level).unwrap().into_iter().collect();
            inside.sort();
            let want: Vec<(usize, usize)> =
                lc["interior"].as_array().unwrap().iter().map(|p| (p[0].as_u64().unwrap() as usize, p[1].as_u64().unwrap() as usize)).collect();
            assert_eq!(inside, want, "{what}: interior");
            assert_eq!(cells_json(&walls::cutaway_layers(&m, &ts, level).unwrap()), lc["cutaway"], "{what}: cutaway");
            let mut r = m.clone();
            let n = walls::retile_walls(&mut r, level, ws).unwrap();
            assert_eq!(n as i64, int(&lc["retile_count"]), "{what}: retile count");
            assert_eq!(cells_json(r.level_layers(level)), lc["retile"], "{what}: retile");
            let mut r = m.clone();
            let n = walls::retile_slabs(&mut r, &ts, level).unwrap();
            assert_eq!(n as i64, int(&lc["slab_count"]), "{what}: slab count");
            assert_eq!(r, Tilemap::from_json(lc["slabs"].clone()).unwrap(), "{what}: slabs");
        }
    }
}

#[test]
fn wall_set_keys_are_complete() {
    let keys = walls::wall_set_keys();
    assert_eq!(keys.len(), 45);
    assert_eq!(keys[0], "west:straight:0");
    assert_eq!(keys[44], "slab:es");
}
