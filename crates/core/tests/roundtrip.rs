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
