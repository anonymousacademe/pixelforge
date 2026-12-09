//! Every fixture loads and saves back to the same JSON the Python version wrote.

use std::path::Path;

use pixelforge_core::workspace::{self, DocKind};
use pixelforge_core::{Sprite, Tilemap};

#[test]
fn fixtures_round_trip() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/art");
    let docs = workspace::scan(&dir);
    assert!(docs.len() >= 8, "found only {} fixtures", docs.len());
    for d in docs {
        let original: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&d.path).unwrap()).unwrap();
        let back = match d.kind {
            DocKind::Sprite => Sprite::from_json(original.clone()).unwrap().to_json(),
            DocKind::Map => Tilemap::from_json(original.clone()).unwrap().to_json(),
        };
        // Every field comes back unchanged; fields older files lack come back as their defaults.
        if let Some(path) = differs(&back, &original) {
            panic!("{}: {path} changed on a load/save round trip", d.name);
        }
    }
}

fn is_default(v: &serde_json::Value) -> bool {
    use serde_json::Value::*;
    match v {
        Null => true,
        Array(a) => a.is_empty(),
        Object(o) => o.is_empty(),
        Number(n) => n.as_u64() == Some(0),
        String(s) => s.is_empty() || s == "orthogonal",
        Bool(_) => false,
    }
}

/// Where `back` differs from `original`, allowing keys `original` lacks if they hold defaults.
fn differs(back: &serde_json::Value, original: &serde_json::Value) -> Option<String> {
    use serde_json::Value::*;
    match (back, original) {
        (Object(b), Object(o)) => {
            if let Some(k) = o.keys().find(|k| !b.contains_key(*k)) {
                return Some(format!("{k} (dropped)"));
            }
            b.iter().find_map(|(k, v)| match o.get(k) {
                Some(ov) => differs(v, ov).map(|p| format!("{k}.{p}")),
                None => (!is_default(v)).then(|| format!("{k} (added {v})")),
            })
        }
        (Array(b), Array(o)) if b.len() == o.len() => {
            b.iter().zip(o).enumerate().find_map(|(i, (x, y))| differs(x, y).map(|p| format!("{i}.{p}")))
        }
        _ => (back != original).then(|| "value".to_string()),
    }
}

/// Key sequences of the dict-valued fields whose insertion order Python keeps.
fn key_orders(doc: &serde_json::Value) -> Vec<Vec<String>> {
    let keys = |v: &serde_json::Value| v.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    let mut out = vec![keys(&doc["tile_kinds"])];
    for field in ["terrains", "wall_sets"] {
        out.extend(doc[field].as_array().into_iter().flatten().map(|t| keys(&t["tiles"])));
    }
    out
}

#[test]
fn dict_key_order_survives_load_save() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/art");
    let text = std::fs::read_to_string(dir.join("iso_base.json")).unwrap();
    let mut doc: serde_json::Value = serde_json::from_str(&text).unwrap();
    // Reverse every map so the order is neither sorted nor generator-natural.
    let reverse = |v: &mut serde_json::Value| {
        let o = v.as_object_mut().unwrap();
        let rev: Vec<_> = o.iter().rev().map(|(k, v)| (k.clone(), v.clone())).collect();
        *o = rev.into_iter().collect();
    };
    reverse(&mut doc["tile_kinds"]);
    for field in ["terrains", "wall_sets"] {
        for t in doc[field].as_array_mut().unwrap() {
            reverse(&mut t["tiles"]);
        }
    }
    let before = key_orders(&doc);
    assert!(before.iter().any(|k| k.len() > 2), "fixture has no maps to check");
    // Through a real file, as the apps do.
    let path = std::env::temp_dir().join(format!("pixelforge-order-{}.json", std::process::id()));
    std::fs::write(&path, serde_json::to_string(&doc).unwrap()).unwrap();
    let sprite = Sprite::load(&path).unwrap();
    sprite.save(&path).unwrap();
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    std::fs::remove_file(&path).ok();
    assert_eq!(key_orders(&saved), before);
}
