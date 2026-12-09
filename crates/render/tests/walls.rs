//! Cutaway renders must match the Python version's reference images exactly
//! (tests/golden_walls, made by reference/golden_walls.py).

use std::path::{Path, PathBuf};

use pixelforge_core::{Sprite, Tilemap};
use pixelforge_render::{Image, RenderOptions, render_map};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn cutaway_renders_match_python() {
    let golden = root().join("tests/golden_walls");
    let art = root().join("tests/fixtures/art");
    let ts = Sprite::load(&art.join("iso_base.json")).unwrap();
    let base = Tilemap::load(&art.join("maps/base.json")).unwrap();
    let cases: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(golden.join("render.json")).unwrap()).unwrap();
    let mut failures = Vec::new();
    for c in &cases {
        let m = if c["map"].is_null() { base.clone() } else { Tilemap::from_json(c["map"].clone()).unwrap() };
        let opts = RenderOptions {
            top_level: c["top_level"].as_u64().map(|t| t as usize),
            cutaway: c["cutaway"].as_bool().unwrap(),
            shadows: c["shadows"].as_bool().unwrap_or(false),
            lighting: c["lighting"].as_bool().unwrap_or(false),
            ..Default::default()
        };
        let got = render_map(&m, &ts, &opts);
        let file = c["file"].as_str().unwrap();
        let want = Image::load_png(&golden.join(file)).unwrap();
        let same = (got.width, got.height) == (want.width, want.height) && got.data == want.data;
        if !same {
            let out = std::env::temp_dir().join(format!("pixelforge-walls-{file}"));
            got.save_png(&out).unwrap();
            failures.push(format!("{file} (ours: {})", out.display()));
        }
    }
    assert!(failures.is_empty(), "{} of {} renders differ:\n{}", failures.len(), cases.len(), failures.join("\n"));
}
