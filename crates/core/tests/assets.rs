//! Asset index, metadata, rename and delete on a copy of the RPG demo's art.

use std::path::{Path, PathBuf};

use pixelforge_core::Tilemap;
use pixelforge_core::assets::{self, AssetKind};

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}

fn demo_copy(tag: &str) -> PathBuf {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../game/art");
    let dir = std::env::temp_dir().join(format!("pixelforge-assets-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&src, &dir);
    dir
}

fn field(dir: &Path) -> Tilemap {
    Tilemap::load(&dir.join("maps/field.json")).unwrap()
}

#[test]
fn index_knows_who_uses_what() {
    let dir = demo_copy("index");
    let idx = assets::index(&dir);
    assert!(idx.problems.is_empty(), "{:?}", idx.problems);
    let slime = idx.get(AssetKind::Sprite, "slime").expect("slime is a sprite");
    assert_eq!(slime.animations, ["idle"]);
    let uses: Vec<String> = idx.uses_of(slime).iter().map(|u| format!("{}: {}", u.map, u.what)).collect();
    assert!(uses.contains(&"field: encounter \"tall grass\"".to_string()), "{uses:?}");
    assert!(uses.iter().any(|u| u.starts_with("field: enemy")), "{uses:?}");
    let ts = idx.get(AssetKind::Tileset, "pixellab_terrain").expect("tileset");
    assert!(ts.tiles > 100);
    assert_eq!(idx.uses_of(ts).len(), 2, "both maps use it");
    let field_map = idx.get(AssetKind::Map, "field").unwrap();
    assert_eq!(idx.uses_of(field_map)[0].what, "door \"to field\"");
    assert!(idx.uses_of(idx.get(AssetKind::Sprite, "hero").unwrap()).is_empty(), "the game uses the hero, no map does");
    assert_eq!(idx.get(AssetKind::Sprite, "tree").unwrap().source(), ("PixelLab".to_string(), false));
    assets::update_meta(&dir, AssetKind::Sprite, "tree", |m| m.source.clear()).unwrap();
    let idx = assets::index(&dir);
    assert_eq!(idx.get(AssetKind::Sprite, "tree").unwrap().source(), ("PixelLab".to_string(), true), "guessed from the notes");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn metadata_is_stored_in_the_file() {
    let dir = demo_copy("meta");
    let meta = assets::update_meta(&dir, AssetKind::Sprite, "bat", |m| {
        *m = Default::default();
        m.add_tag("enemy");
        m.status = "draft".into();
        m.source = "PixelLab".into();
        m.terms = "no AI training".into();
    })
    .unwrap();
    let idx = assets::index(&dir);
    let bat = idx.get(AssetKind::Sprite, "bat").unwrap();
    assert_eq!(bat.meta, meta);
    assert_eq!(bat.source(), ("PixelLab".to_string(), false));
    assert!(bat.matches("enemy draft"));
    assert!(!bat.matches("final"));
    assert!(idx.tags().contains(&"enemy".to_string()));
    // Maps keep metadata too.
    assets::update_meta(&dir, AssetKind::Map, "meadow", |m| m.status = "final".into()).unwrap();
    assert_eq!(assets::index(&dir).get(AssetKind::Map, "meadow").unwrap().meta.status, "final");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn rename_updates_the_maps() {
    let dir = demo_copy("rename");
    let r = assets::rename(&dir, AssetKind::Sprite, "slime", "green slime").unwrap();
    assert_eq!(r.maps, [("field".to_string(), 3)], "encounter list and two enemy markers");
    assert!(!dir.join("slime.json").exists() && dir.join("green slime.json").exists());
    let f = field(&dir);
    let enc = f.markers.iter().find(|k| k["type"] == "encounter").unwrap();
    assert_eq!(enc["props"]["enemies"], "green slime, bat");
    assert!(assets::index(&dir).problems.is_empty());

    assets::rename(&dir, AssetKind::Tileset, "pixellab_terrain", "terrain").unwrap();
    assert_eq!(field(&dir).tileset, "terrain");
    let r = assets::rename(&dir, AssetKind::Map, "field", "wilds").unwrap();
    assert_eq!(r.maps, [("meadow".to_string(), 1)], "the meadow's door");
    assert!(assets::index(&dir).problems.is_empty());

    assert!(assets::rename(&dir, AssetKind::Sprite, "bat", "tree").is_err(), "taken");
    assert!(assets::rename(&dir, AssetKind::Sprite, "bat", "a,b").is_err(), "bad name");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn delete_goes_to_trash_and_guards_used_assets() {
    let dir = demo_copy("delete");
    let err = assets::delete(&dir, AssetKind::Sprite, "villager", false).unwrap_err().to_string();
    assert!(err.contains("meadow (npc \"elder\")"), "{err}");
    let to = assets::delete(&dir, AssetKind::Sprite, "hero", false).unwrap();
    assert!(to.starts_with(dir.join(".trash")) && to.is_file());
    assert!(assets::index(&dir).get(AssetKind::Sprite, "hero").is_none(), "trash is not scanned");
    assets::delete(&dir, AssetKind::Sprite, "villager", true).unwrap();
    let idx = assets::index(&dir);
    assert_eq!(idx.problems.len(), 1);
    assert!(idx.problems[0].message.contains("sprite villager not found"), "{:?}", idx.problems);
    std::fs::remove_dir_all(&dir).unwrap();
}
