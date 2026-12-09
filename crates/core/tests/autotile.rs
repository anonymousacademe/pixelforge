//! Golden tests: autotile, roof tiles and map helpers must match the Python implementation exactly.

use std::path::PathBuf;

use pixelforge_core::Sprite;
use pixelforge_core::Tilemap;
use pixelforge_core::autotile::*;
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests")
}

fn golden() -> PathBuf {
    root().join("golden_autotile")
}

fn read(path: PathBuf) -> Value {
    serde_json::from_str(
        &std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())),
    )
    .unwrap()
}

fn tileset(r: &str) -> Sprite {
    let path = match r.strip_prefix("fixture:") {
        Some(f) => root().join("fixtures/art").join(f),
        None => golden().join(r),
    };
    Sprite::from_json(read(path)).unwrap()
}

/// Compare through a load/save round trip so defaults (e.g. an empty terrain kind) normalize.
fn assert_sprite(got: &Sprite, expected_file: &str, what: &str) {
    let want = Sprite::from_json(read(golden().join(expected_file)))
        .unwrap()
        .to_json();
    // Only the fields autotiling touches: Python fills defaults (tile_props, ...) Rust leaves out.
    let g = got.to_json();
    for k in [
        "name",
        "width",
        "height",
        "palette",
        "layers",
        "durations",
        "cels",
        "tile_size",
        "iso_floor",
        "terrains",
        "tile_kinds",
    ] {
        assert!(
            g[k] == want[k],
            "{what}: field {k} differs from {expected_file}"
        );
    }
}

fn assert_map(got: &Tilemap, expected: &Value, what: &str) {
    let want = Tilemap::from_json(expected.clone()).unwrap().to_json();
    assert!(got.to_json() == want, "{what}: map differs");
}

fn ints(v: &Value) -> Vec<i32> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_i64().unwrap() as i32)
        .collect()
}

#[test]
fn blob_table() {
    assert_eq!(blob_masks().len(), 47);
    assert_eq!(&blob_masks()[..6], &[0, 1, 4, 5, 7, 16]);
}

#[test]
fn golden_cases() {
    let manifest = read(golden().join("manifest.json"));
    let mut seen = std::collections::BTreeMap::<String, usize>::new();
    for (n, case) in manifest["cases"].as_array().unwrap().iter().enumerate() {
        let op = case["op"].as_str().unwrap();
        *seen.entry(op.to_string()).or_default() += 1;
        let what = format!("case {n} ({op})");
        match op {
            "autotile" => {
                let mut s = tileset(case["input"].as_str().unwrap());
                let kind = case["kind"].as_str();
                generate_autotile(
                    &mut s,
                    case["name"].as_str().unwrap(),
                    &ints(&case["source"]),
                    kind,
                )
                .unwrap();
                assert_sprite(&s, case["expected"].as_str().unwrap(), &what);
            }
            "roof" => {
                let mut s = tileset(case["input"].as_str().unwrap());
                let tiles = ints(&case["tiles"]);
                let u = |k: &str| case[k].as_u64().unwrap() as u8;
                generate_roof_tiles(
                    &mut s,
                    &tiles,
                    u("top"),
                    u("mid"),
                    u("dark"),
                    u("outline"),
                    case["style"].as_str().unwrap(),
                    case["shadow"].as_u64().map(|v| v as u8),
                )
                .unwrap();
                if let Some(then) = case.get("then") {
                    generate_autotile(
                        &mut s,
                        then["name"].as_str().unwrap(),
                        &tiles,
                        then["kind"].as_str(),
                    )
                    .unwrap();
                }
                assert_sprite(&s, case["expected"].as_str().unwrap(), &what);
            }
            "queries" => {
                let s = tileset(case["tileset"].as_str().unwrap());
                let mut members: Vec<i32> = terrain_members(&s).into_iter().collect();
                members.sort();
                assert_eq!(members, ints(&case["terrain_members"]), "{what}");
                let order: Vec<&str> = case["layer_order"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap())
                    .collect();
                assert_eq!(layer_order(&s), order, "{what}");
                let mut roofs: Vec<String> = roof_layers(&s).into_iter().collect();
                roofs.sort();
                let want: Vec<&str> = case["roof_layers"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap())
                    .collect();
                assert_eq!(roofs, want, "{what}");
                for t in &s.terrains {
                    assert_eq!(
                        is_roof(t),
                        case["is_roof"][&t.name].as_bool().unwrap(),
                        "{what} {}",
                        t.name
                    );
                }
                let kinds = case["tile_kinds"].as_array().unwrap();
                assert_eq!(kinds.len(), s.tile_count());
                for (i, k) in kinds.iter().enumerate() {
                    assert_eq!(
                        tile_kind(&s, i as i32).unwrap(),
                        k.as_str().unwrap(),
                        "{what} tile {i}"
                    );
                }
            }
            "retile" => {
                let ts = tileset(case["tileset"].as_str().unwrap());
                let mut m = Tilemap::from_json(case["map"].clone()).unwrap();
                let terrain = ts
                    .terrains
                    .iter()
                    .find(|t| t.name == case["terrain"].as_str().unwrap())
                    .unwrap();
                let count = retile(
                    &mut m,
                    case["layer"].as_u64().unwrap() as usize,
                    terrain,
                    case["border"].as_bool().unwrap(),
                    case["level"].as_u64().unwrap() as usize,
                )
                .unwrap();
                assert_eq!(count as u64, case["count"].as_u64().unwrap(), "{what}");
                assert_map(&m, &case["expected_map"], &what);
            }
            "ensure_layer" => {
                let ts = tileset(case["tileset"].as_str().unwrap());
                let mut m = Tilemap::from_json(case["map"].clone()).unwrap();
                let idx = ensure_layer(
                    &mut m,
                    &ts,
                    case["name"].as_str().unwrap(),
                    case["level"].as_u64().unwrap() as usize,
                )
                .unwrap();
                assert_eq!(
                    idx as u64,
                    case["expected_index"].as_u64().unwrap(),
                    "{what}"
                );
                assert_map(&m, &case["expected_map"], &what);
            }
            "level_height" => {
                let ts = tileset(case["tileset"].as_str().unwrap());
                let m = Tilemap::from_json(case["map"].clone()).unwrap();
                assert_eq!(
                    level_height(&m, &ts).unwrap() as u64,
                    case["expected"].as_u64().unwrap(),
                    "{what}"
                );
            }
            other => panic!("unknown op {other}"),
        }
    }
    eprintln!("{seen:?}");
}
