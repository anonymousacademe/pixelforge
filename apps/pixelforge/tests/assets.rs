//! The Assets view off-screen, on a temporary copy of the RPG demo's art: browse, filter,
//! tag, rename (maps follow), delete to trash, and open.

use std::path::{Path, PathBuf};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use pixelforge_core::assets::AssetKind;
use pixelforge_core::{Sprite, Tilemap};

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
    let dir = std::env::temp_dir().join(format!("pixelforge-assets-ui-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&src, &dir);
    dir
}

fn shot(h: &mut Harness<pixelforge::App>, name: &str) {
    let img = h.render().expect("render");
    let dir = std::env::var("PF_SHOTS").unwrap_or_else(|_| std::env::temp_dir().join("pixelforge-ui").display().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    img.save(Path::new(&dir).join(format!("{name}.png"))).unwrap();
}

fn harness(dir: &Path) -> Harness<'static, pixelforge::App> {
    let dir = dir.to_path_buf();
    let mut h = Harness::builder()
        .with_size([1400.0, 900.0])
        .wgpu()
        .build_eframe(move |cc| pixelforge::App::new(&cc.egui_ctx, Some(dir.clone())));
    h.run_steps(3);
    h
}

#[test]
fn browse_tag_rename_delete_open() {
    let dir = demo_copy("browse");
    // Start the slime with no metadata, so its source is only guessed from its notes.
    pixelforge_core::assets::update_meta(&dir, AssetKind::Sprite, "slime", |m| *m = Default::default()).unwrap();
    let mut h = harness(&dir);
    h.get_by_label("Assets").click();
    h.run_steps(4);
    assert!(h.state().show_assets);
    assert_eq!(h.state().assets.index.assets.len(), 11);

    // Select the slime: its details show which maps use it.
    h.get_by_label("sprite slime").click();
    h.run_steps(3);
    h.get_by_label("field: encounter \"tall grass\"");
    h.get_by_label("Set source to PixelLab").click();
    h.run_steps(2);
    h.state_mut().assets.tag_buf = "enemy, field".into();
    h.run_steps(1);
    h.get_by_label("Add tag").click();
    h.run_steps(3);
    let s = Sprite::load(&dir.join("slime.json")).unwrap();
    assert_eq!(s.extra["asset"]["tags"], serde_json::json!(["enemy", "field"]));
    assert_eq!(s.extra["asset"]["source"], "PixelLab");
    assert_eq!(s.frame_count(), 5, "the pixels survive a metadata change");

    // Filter by text.
    h.state_mut().assets.search = "enemy field".into();
    h.run_steps(3);
    h.get_by_label("1 of 11 assets");
    shot(&mut h, "assets_browser");
    h.state_mut().assets.search.clear();
    h.run_steps(2);

    // Rename: the field map's encounter and enemy markers follow.
    h.state_mut().assets.rename_buf = "green slime".into();
    h.run_steps(1);
    h.get_by_label("Rename").click();
    h.run_steps(4);
    assert!(dir.join("green slime.json").is_file() && !dir.join("slime.json").exists());
    let field = Tilemap::load(&dir.join("maps/field.json")).unwrap();
    let enc = field.markers.iter().find(|k| k["type"] == "encounter").unwrap();
    assert_eq!(enc["props"]["enemies"], "green slime, bat");
    assert!(h.state().status.contains("3 reference(s) updated in field"), "{}", h.state().status);
    assert!(h.state().assets.index.problems.is_empty());

    // Delete the villager: it warns that the meadow uses it, then moves it to .trash.
    h.get_by_label("sprite villager").click();
    h.run_steps(2);
    h.get_by_label("Delete…").click();
    h.run_steps(2);
    h.get_by_label_contains("used 1 time(s)");
    h.get_by_label("Move to trash").click();
    h.run_steps(4);
    assert!(dir.join(".trash/villager.json").is_file());
    assert_eq!(h.state().assets.index.problems.len(), 1, "the elder's sprite is now missing");
    h.get_by_label("1 broken reference");
    shot(&mut h, "assets_problem");

    // Open a map from the grid.
    h.get_by_label("map field").click();
    h.run_steps(2);
    h.get_by_label("Open").click();
    h.run_steps(3);
    assert!(!h.state().show_assets);
    assert_eq!(h.state().open.as_ref().unwrap().entry.name, "field");
    assert_eq!(h.state().assets.selected, Some((AssetKind::Map, "field".into())));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn pick_another_candidate() {
    use pixelforge_core::generate::{self, Provenance, Request};
    let dir = demo_copy("candidates");
    // Make the slime look like a pro image with three candidates.
    let path = dir.join("slime.json");
    let mut s = Sprite::load(&path).unwrap();
    let req = Request::Image { prompt: "slime".into(), width: 32, height: 32, view: "low top-down".into(), outline: String::new(), detail: String::new(), transparent: true, role: None, quality: generate::Quality::Pro, style_from: vec![], seed: None };
    generate::stamp(&mut s, &Provenance { provider: "pixellab".into(), request: req, ids: serde_json::json!({"candidates": 3, "picked": 0}), used: Some(10.0), time: 0, style: None, checks: vec![], added: vec![] });
    s.save(&path).unwrap();
    let cands = pixelforge_gen::candidates_dir(&dir, "slime");
    std::fs::create_dir_all(&cands).unwrap();
    for i in 0..3u8 {
        let mut img = pixelforge_render::Image::new(32, 32);
        for y in 8..32 {
            for x in 4 + i as usize * 4..28 {
                img.put(x, y, [60 + i * 60, 160, 80, 255]);
            }
        }
        img.save_png(&cands.join(format!("{i:02}.png"))).unwrap();
    }
    let mut h = harness(&dir);
    h.get_by_label("Assets").click();
    h.run_steps(4);
    h.get_by_label("sprite slime").click();
    h.run_steps(4);
    h.get_by_label("Candidates (3)");
    shot(&mut h, "assets-candidates");
    h.get_by_label("candidate 2").click();
    h.run_steps(4);
    let p = Provenance::of(&Sprite::load(&path).unwrap()).unwrap();
    assert_eq!(p.ids["picked"].as_u64(), Some(2));
    assert!(h.state().status.contains("now uses candidate 2"), "{}", h.state().status);
    std::fs::remove_dir_all(&dir).unwrap();
}
