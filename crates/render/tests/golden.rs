//! The Rust renders must match the Python version's reference images exactly
//! (tests/golden, made by reference/make_golden.py).

use std::path::{Path, PathBuf};

use pixelforge_core::workspace;
use pixelforge_render::{Image, RenderOptions, composite, render_map};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn matches_python_reference_images() {
    let art = root().join("tests/fixtures/art");
    let golden = root().join("tests/golden");
    let manifest: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(golden.join("manifest.json")).unwrap()).unwrap();
    let mut failures = Vec::new();
    for case in &manifest {
        let name = case["name"].as_str().unwrap();
        let got = match case["kind"].as_str().unwrap() {
            "sprite" => composite(&workspace::load_sprite(&art, name).unwrap(), case["frame"].as_u64().unwrap() as usize, None),
            "map" => {
                let m = workspace::load_map(&art, name).unwrap();
                let ts = workspace::load_sprite(&art, &m.tileset).unwrap();
                let opts = RenderOptions { top_level: case["top_level"].as_u64().map(|t| t as usize), ..Default::default() };
                render_map(&m, &ts, &opts)
            }
            k => panic!("unknown case kind {k}"),
        };
        let file = case["file"].as_str().unwrap();
        let want = Image::load_png(&golden.join(file)).unwrap();
        if let Some(why) = diff(&got, &want) {
            let out = std::env::temp_dir().join(format!("pixelforge-golden-{file}"));
            got.save_png(&out).unwrap();
            failures.push(format!("{file}: {why} (ours: {})", out.display()));
        }
    }
    assert!(failures.is_empty(), "{} of {} cases differ:\n{}", failures.len(), manifest.len(), failures.join("\n"));
}

fn diff(a: &Image, b: &Image) -> Option<String> {
    if (a.width, a.height) != (b.width, b.height) {
        return Some(format!("size {}x{} vs {}x{}", a.width, a.height, b.width, b.height));
    }
    let bad: Vec<_> = (0..a.width * a.height).filter(|&i| a.data[i * 4..i * 4 + 4] != b.data[i * 4..i * 4 + 4]).collect();
    let i = *bad.first()?;
    let (x, y) = (i % a.width, i / a.width);
    Some(format!("{} pixels differ, first at ({x}, {y}): {:?} vs {:?}", bad.len(), a.pixel(x, y), b.pixel(x, y)))
}
