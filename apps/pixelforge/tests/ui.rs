//! Drive the app off-screen and save what it looks like.

use std::path::Path;

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

fn shot(h: &mut Harness<pixelforge::App>, name: &str) {
    let img = h.render().expect("render");
    let dir = std::env::var("PF_SHOTS").unwrap_or_else(|_| std::env::temp_dir().join("pixelforge-ui").display().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    img.save(Path::new(&dir).join(format!("{name}.png"))).unwrap();
}

#[test]
fn browse_sprites_and_maps() {
    let art = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/art");
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .wgpu()
        .build_eframe(|cc| pixelforge::App::new(&cc.egui_ctx, Some(art.clone())));
    h.run_steps(3);
    assert!(h.state().docs.len() >= 8);

    h.get_by_label("slime").click();
    h.run_steps(3);
    shot(&mut h, "sprite_slime");

    h.get_by_label("iso_base  ·  tileset").click();
    h.run_steps(3);
    shot(&mut h, "tileset_iso_base");

    h.get_by_label("base  ·  iso_base").click();
    h.run_steps(3);
    shot(&mut h, "map_base");
    h.get_by_label("Level 0").click();
    h.run_steps(3);
    shot(&mut h, "map_base_level0");
    h.get_by_label("Level 1").click();
    h.get_by_label("Cutaway (lower walls in front of rooms)").click();
    h.get_by_label("Shadows").click();
    h.get_by_label("Lighting (dark rooms, light markers)").click();
    h.run_steps(3);
    shot(&mut h, "map_base_lit");

    h.get_by_label("fantasy_meadow  ·  fantasy_terrain").click();
    h.run_steps(3);
    shot(&mut h, "map_fantasy_meadow");
}
