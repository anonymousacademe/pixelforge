//! Golden tests for lint, palette, templates and Tiled export against the Python output
//! (see reference/golden_lint_export.py).

use std::path::{Path, PathBuf};

use pixelforge_core::lint::lint_frame;
use pixelforge_core::palette::{nearest, ramp, save_project};
use pixelforge_core::template::{Template, make_template, place_template, template_tilemap};
use pixelforge_core::tiled::{tmx_text, tsx_text, write_tmx, write_tsx};
use pixelforge_core::{Sprite, Tilemap};
use serde_json::Value;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests")
}

fn golden() -> PathBuf {
    root().join("golden_lint_export")
}

fn manifest() -> Value {
    serde_json::from_str(&std::fs::read_to_string(golden().join("manifest.json")).unwrap()).unwrap()
}

fn resolve(r: &str) -> PathBuf {
    match r.strip_prefix("fixture:") {
        Some(f) => root().join("fixtures/art").join(f),
        None => golden().join(r),
    }
}

fn sprite(r: &str) -> Sprite {
    Sprite::load(&resolve(r)).unwrap()
}

fn map(r: &str) -> Tilemap {
    Tilemap::load(&resolve(r)).unwrap()
}

fn usize_of(v: &Value) -> usize {
    v.as_u64().unwrap() as usize
}

#[test]
fn lint_matches_python() {
    let m = manifest();
    let cases = m["lint"].as_array().unwrap();
    let mut total = 0;
    for c in cases {
        let s = sprite(c["sprite"].as_str().unwrap());
        let pp: Option<Vec<String>> = c["project_palette"].as_array().map(|a| a.iter().map(|v| v.as_str().unwrap().to_string()).collect());
        let got = lint_frame(&s, usize_of(&c["frame"]), pp.as_deref());
        if c["expected"].is_null() {
            assert!(got.is_err());
            continue;
        }
        let got = serde_json::to_value(got.unwrap()).unwrap();
        assert_eq!(got, c["expected"], "{} frame {} palette {:?}", c["sprite"], c["frame"], c["project_palette"]);
        total += got.as_array().unwrap().len();
    }
    assert!(total > 200, "golden lint cases should find plenty of issues, found {total}");
}

#[test]
fn ramp_matches_python() {
    for c in manifest()["ramp"].as_array().unwrap() {
        let got = ramp(c["base"].as_str().unwrap(), usize_of(&c["steps"]), c["hue_shift"].as_f64().unwrap(), c["spread"].as_f64().unwrap());
        match c["expected"].as_array() {
            None => assert!(got.is_err(), "{c}"),
            Some(exp) => {
                let exp: Vec<&str> = exp.iter().map(|v| v.as_str().unwrap()).collect();
                assert_eq!(got.unwrap(), exp, "{c}");
            }
        }
    }
}

#[test]
fn nearest_matches_python() {
    for c in manifest()["nearest"].as_array().unwrap() {
        let pal: Vec<String> = c["palette"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        let got = nearest(c["color"].as_str().unwrap(), &pal);
        match c["expected"].as_u64() {
            None => assert!(got.is_err()),
            Some(i) => assert_eq!(got.unwrap(), i as usize, "{c}"),
        }
    }
}

#[test]
fn project_file_is_byte_identical() {
    let m = manifest();
    let dir = std::env::temp_dir().join(format!("pf_lint_export_{}", std::process::id()));
    save_project(&dir, &m["project"]["data"]).unwrap();
    let text = std::fs::read_to_string(pixelforge_core::palette::project_path(&dir)).unwrap();
    assert_eq!(text, m["project"]["expected_text"].as_str().unwrap());
    assert_eq!(pixelforge_core::palette::load_project(&dir).unwrap(), m["project"]["data"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn tiled_export_is_byte_identical() {
    let m = manifest();
    let dir = std::env::temp_dir().join(format!("pf_lint_export_tiled_{}", std::process::id()));
    let (mut tsx, mut tmx) = (0, 0);
    for c in m["tiled"].as_array().unwrap() {
        if c["kind"] == "tsx" {
            let ts = sprite(c["tileset"].as_str().unwrap());
            let text = tsx_text(&ts, c["png"].as_str().unwrap()).unwrap();
            assert_eq!(text, c["expected"].as_str().unwrap(), "tsx {}", c["tileset"]);
            let path = write_tsx(&ts, c["png"].as_str().unwrap(), &dir.join("a/x.tsx")).unwrap();
            assert_eq!(std::fs::read_to_string(path).unwrap(), text);
            tsx += 1;
        } else {
            let (mp, ts) = (map(c["map"].as_str().unwrap()), sprite(c["tileset"].as_str().unwrap()));
            let name = c["tsx"].as_str().unwrap();
            let out = tmx_text(&mp, &ts, name).unwrap();
            assert_eq!(out.tmx, c["expected_tmx"].as_str().unwrap(), "tmx {}", c["map"]);
            assert_eq!(out.tmj, c["expected_tmj"].as_str().unwrap(), "tmj {}", c["map"]);
            let (a, b) = write_tmx(&mp, &ts, name, &dir.join("m.tmx")).unwrap();
            assert_eq!(std::fs::read_to_string(a).unwrap(), out.tmx);
            assert_eq!(std::fs::read_to_string(b).unwrap(), out.tmj);
            tmx += 1;
        }
    }
    assert!(tsx >= 5 && tmx >= 5);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn templates_match_python() {
    let m = manifest();
    let (mut makes, mut places, mut previews, mut errors) = (0, 0, 0, 0);
    for c in m["templates"].as_array().unwrap() {
        match c["kind"].as_str().unwrap() {
            "make" => {
                let mp = map(c["map"].as_str().unwrap());
                let a = &c["args"];
                let got = make_template(&mp, a["name"].as_str().unwrap(), usize_of(&a["x"]), usize_of(&a["y"]), usize_of(&a["w"]), usize_of(&a["h"]), usize_of(&a["level"]), usize_of(&a["levels"]));
                match c["error"].as_str() {
                    Some(e) => {
                        assert_eq!(got.unwrap_err().to_string(), e, "{a}");
                        errors += 1;
                    }
                    None => assert_eq!(got.unwrap().to_json(), c["expected"], "{} {a}", c["map"]),
                }
                makes += 1;
            }
            "place" => {
                let mut mp = map(c["map"].as_str().unwrap());
                let ts = sprite(c["tileset"].as_str().unwrap());
                let t = Template::from_json(&c["template"]).unwrap();
                let a = &c["args"];
                let go = |mp: &mut Tilemap| {
                    place_template(mp, &ts, &t, usize_of(&a["x"]), usize_of(&a["y"]), usize_of(&a["level"]), a["replace"].as_bool().unwrap(), a["mirror_x"].as_bool().unwrap(), a["mirror_y"].as_bool().unwrap())
                };
                let mut got = go(&mut mp);
                if c.get("twice").is_some_and(|t| t.as_bool() == Some(true)) {
                    got = go(&mut mp);
                }
                match c["error"].as_str() {
                    Some(e) => {
                        assert_eq!(got.unwrap_err().to_string(), e, "{a}");
                        errors += 1;
                    }
                    None => {
                        let touched: Vec<usize> = c["touched"].as_array().unwrap().iter().map(usize_of).collect();
                        assert_eq!(got.unwrap(), touched);
                        assert_eq!(mp.to_json(), c["expected"], "place {} {a}", c["map"]);
                    }
                }
                places += 1;
            }
            _ => {
                let t = Template::from_json(&c["template"]).unwrap();
                assert_eq!(template_tilemap(&t).unwrap().to_json(), c["expected"]);
                previews += 1;
            }
        }
    }
    println!("{makes} make, {places} place, {previews} preview, {errors} error cases");
    assert!(makes > 50 && places > 50 && previews > 10 && errors > 5);
}
