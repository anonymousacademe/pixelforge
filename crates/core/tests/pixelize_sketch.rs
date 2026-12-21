//! Sketch mode against the Python `imaging.pixelize(mode="sketch")`, sprite for sprite and note
//! for note (see reference/golden_pixelize.py).

use std::path::{Path, PathBuf};

use pixelforge_core::Sprite;
use pixelforge_core::color::parse_hex;
use pixelforge_core::pixelize::{RgbaImage, SketchBackground, SketchOptions, pixelize_sketch};
use serde_json::Value;

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden_pixelize")
}

pub fn load_png(path: &Path) -> RgbaImage {
    let mut dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
    dec.set_transformations(png::Transformations::EXPAND);
    let mut reader = dec.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    let n = (info.width * info.height) as usize;
    let data = match info.color_type {
        png::ColorType::Rgba => buf[..n * 4].to_vec(),
        png::ColorType::Rgb => buf[..n * 3].chunks(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        t => panic!("unexpected {t:?}"),
    };
    RgbaImage::from_raw(info.width as usize, info.height as usize, data).unwrap()
}

fn options(o: &Value) -> SketchOptions {
    let num = |k: &str| o.get(k).and_then(Value::as_u64).map(|v| v as usize);
    SketchOptions {
        width: num("width"),
        height: num("height"),
        palette: o.get("palette").map(|p| p.as_array().unwrap().iter().map(|c| parse_hex(c.as_str().unwrap()).unwrap()).collect()),
        max_colors: num("max_colors").unwrap_or(16),
        outline: o.get("outline").map(|c| parse_hex(c.as_str().unwrap()).unwrap()),
        background: match o.get("background").and_then(Value::as_str) {
            Some("keep") => SketchBackground::Keep,
            Some("remove") => SketchBackground::Remove,
            _ => SketchBackground::Auto,
        },
    }
}

#[test]
fn sketch_mode_matches_python() {
    let manifest: Value = serde_json::from_str(&std::fs::read_to_string(golden().join("manifest.json")).unwrap()).unwrap();
    let mut failed = Vec::new();
    for case in manifest.as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let img = load_png(&golden().join(case["input"].as_str().unwrap()));
        let (got, notes) = pixelize_sketch(&img, name, &options(&case["options"])).unwrap();
        let want = Sprite::load(&golden().join(case["expected"].as_str().unwrap())).unwrap();
        let want_notes: Vec<String> = case["notes"].as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect();
        let same = (got.width, got.height) == (want.width, want.height) && got.palette == want.palette && got.cels == want.cels;
        if !same || notes != want_notes {
            let diff = if (got.width, got.height) == (want.width, want.height) {
                got.cels[0][0].pixels.iter().zip(&want.cels[0][0].pixels).filter(|(a, b)| a != b).count()
            } else {
                usize::MAX
            };
            failed.push(format!(
                "{name}: size {}x{} vs {}x{}, palette {:?} vs {:?}, {diff} pixels differ\n  notes {notes:?}\n   want {want_notes:?}",
                got.width, got.height, want.width, want.height, got.palette.len(), want.palette.len()
            ));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}
