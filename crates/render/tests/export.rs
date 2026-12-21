//! The game export on a temporary copy of the fixtures, with RPG markers added.

use std::path::{Path, PathBuf};

use pixelforge_core::mapedit::new_marker;
use pixelforge_core::{Sprite, Tilemap};
use pixelforge_render::export::{export_workspace, split_tag};
use serde_json::{Value, json};

fn copy_fixtures(tag: &str) -> PathBuf {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/art");
    let dst = std::env::temp_dir().join(format!("pixelforge-export-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dst);
    std::fs::create_dir_all(dst.join("maps")).unwrap();
    for sub in ["", "maps"] {
        for e in std::fs::read_dir(src.join(sub)).unwrap() {
            let p = e.unwrap().path();
            if p.is_file() {
                std::fs::copy(&p, dst.join(sub).join(p.file_name().unwrap())).unwrap();
            }
        }
    }
    dst
}

fn read(p: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn marker(m: &mut Tilemap, kind: &str, name: &str, x: f64, y: f64, props: Value) {
    let mut k = new_marker(m, kind, "point", 0, x, y, 0.0, 0.0).unwrap();
    k["name"] = name.into();
    k["props"] = props;
    m.markers.push(k);
}

#[test]
fn export_rpg_workspace() {
    let art = copy_fixtures("rpg");
    let out = art.join("game");

    // The hero fixture is marked as a reference image (skipped by the export); make it game art.
    let hp = art.join("hero.json");
    let mut hero = Sprite::load(&hp).unwrap();
    hero.extra.insert("reference".into(), json!(false));
    hero.save(&hp).unwrap();

    // Water blocks movement; a start point, a door to the other map, an NPC and an encounter zone.
    let ts_path = art.join("fantasy_terrain.json");
    let mut ts = Sprite::load(&ts_path).unwrap();
    ts.extra.insert("terrain_props".into(), json!({"water": {"solid": true}}));
    ts.save(&ts_path).unwrap();
    let mp = art.join("maps/fantasy_meadow.json");
    let mut m = Tilemap::load(&mp).unwrap();
    marker(&mut m, "spawn", "start", 2.5, 2.5, json!({}));
    marker(&mut m, "door", "to meadow", 20.5, 8.5, json!({"to_map": "Meadow", "to": "arrive"}));
    marker(&mut m, "npc", "elder", 5.5, 9.5, json!({"sprite": "slime", "dialogue": "Welcome!"}));
    marker(&mut m, "door", "broken", 1.5, 1.5, json!({"to_map": "Nowhere"}));
    m.save(&mp).unwrap();
    let mp2 = art.join("maps/Meadow.json");
    let mut m2 = Tilemap::load(&mp2).unwrap();
    marker(&mut m2, "spawn", "arrive", 1.5, 1.5, json!({}));
    let mut zone = new_marker(&m2, "encounter", "rect", 0, 4.0, 4.0, 6.0, 5.0).unwrap();
    zone["props"] = json!({"enemies": "slime, ghost", "rate": 0.1});
    m2.markers.push(zone);
    m2.save(&mp2).unwrap();

    let report = export_workspace(&art, &out).unwrap();
    assert_eq!(report.maps, 3);
    assert!(report.sprites >= 2, "hero and slime");
    let w = report.warnings.join("\n");
    assert!(w.contains("Nowhere is not a map"), "{w}");
    assert!(w.contains("enemy sprite ghost not found"), "{w}");
    assert!(!w.contains("No start point"), "{w}");

    let game = read(&out.join("game.json"));
    assert_eq!(game["format"], "pixelforge-game/1");
    assert_eq!(game["start"], json!({"map": "fantasy_meadow", "marker": "start"}));
    assert!(out.join("tilesets/fantasy_terrain.png").is_file());

    let map = read(&out.join(game["maps"]["fantasy_meadow"].as_str().unwrap()));
    assert_eq!(map["format"], "pixelforge-runtime/1");
    assert_eq!(map["units"], "cells");
    assert_eq!(map["size"], json!([24, 16]));
    let lv = &map["levels"][0];
    let roles: Vec<(&str, &str)> =
        lv["layers"].as_array().unwrap().iter().map(|l| (l["name"].as_str().unwrap(), l["role"].as_str().unwrap())).collect();
    assert!(roles.contains(&("deco", "deco")) && roles.contains(&("ground", "ground")), "{roles:?}");
    // Every water cell is solid; cells with no water and only plain ground aren't.
    let water = lv["layers"].as_array().unwrap().iter().find(|l| l["name"] == "water").unwrap();
    let solid = lv["solid"].as_array().unwrap();
    let wet: Vec<usize> = water["data"].as_array().unwrap().iter().enumerate().filter(|(_, v)| v.as_i64().unwrap() >= 0).map(|(i, _)| i).collect();
    assert!(!wet.is_empty());
    assert!(wet.iter().all(|&i| solid[i] == 1));
    assert!(solid.iter().any(|v| v == 0));
    let t = &map["tileset"]["tiles"][water["data"][wet[0]].as_i64().unwrap().to_string()];
    assert_eq!(t["terrain"], "water");
    assert_eq!(t["solid"], true);
    assert_eq!(map["markers"].as_array().unwrap().len(), 4);

    // Isometric: walls become blocking cell edges, doors don't block.
    let base = read(&out.join("maps/base.json"));
    assert_eq!(base["orientation"], "isometric");
    assert!(base["iso"]["floor"] == json!([64, 32]));
    let edges = base["levels"][0]["edges"].as_array().unwrap();
    assert!(edges.iter().any(|e| e["kind"] == "wall" && e["blocks_move"] == true));
    assert!(edges.iter().all(|e| e["side"] == "w" || e["side"] == "n"));
    if let Some(d) = edges.iter().find(|e| e["kind"] == "door") {
        assert_eq!(d["blocks_move"], false);
    }
    assert!(base["levels"][0]["floor"].as_array().unwrap().iter().any(|v| v == 1));

    // Sheets: frames, animations, the ground point from the slime's origin slice.
    let slime = read(&out.join("sprites/slime.json"));
    assert_eq!(slime["format"], "pixelforge-sheet/1");
    assert_eq!(slime["count"], 2);
    assert_eq!(slime["anims"]["idle"]["loop"], true);
    assert_eq!(slime["anchor"], json!([8.0, 15.0]));
    assert!(out.join("sprites/slime.png").is_file());
    let hero = read(&out.join("sprites/hero.json"));
    assert_eq!(hero["anchor"], json!([8.0, 16.0]), "bottom center without a pivot slice");
    let _ = std::fs::remove_dir_all(&art);
}

#[test]
fn tag_names() {
    assert_eq!(split_tag("walk_down"), ("walk", Some("down")));
    assert_eq!(split_tag("idle_se"), ("idle", Some("se")));
    assert_eq!(split_tag("idle"), ("idle", None));
    assert_eq!(split_tag("power_up"), ("power", Some("up")));
    assert_eq!(split_tag("big_attack"), ("big_attack", None));
}
