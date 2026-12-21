//! Edit maps with the mouse off-screen: terrain strokes, erasing, rooms of walls, markers,
//! undo/redo and saving. Works on a temporary copy of the fixtures, never on real art.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Event, PointerButton, Pos2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use pixelforge_core::Tilemap;

fn copy_fixtures(tag: &str) -> PathBuf {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/art");
    let dst = std::env::temp_dir().join(format!("pixelforge-mapedit-{tag}-{}", std::process::id()));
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

fn shot(h: &mut Harness<pixelforge::App>, name: &str) {
    let img = h.render().expect("render");
    let dir = std::env::var("PF_SHOTS").unwrap_or_else(|_| std::env::temp_dir().join("pixelforge-ui").display().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    img.save(Path::new(&dir).join(format!("{name}.png"))).unwrap();
}

fn button(h: &mut Harness<pixelforge::App>, pos: Pos2, b: PointerButton, pressed: bool) {
    h.event(Event::PointerButton { pos, button: b, pressed, modifiers: egui::Modifiers::NONE });
    h.run_steps(1);
}

fn drag_with(h: &mut Harness<pixelforge::App>, b: PointerButton, from: Pos2, to: Pos2) {
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    button(h, from, b, true);
    for i in 1..=10 {
        h.event(Event::PointerMoved(from + (to - from) * (i as f32 / 10.0)));
        h.run_steps(1);
    }
    button(h, to, b, false);
}

fn click(h: &mut Harness<pixelforge::App>, at: Pos2) {
    drag_with(h, PointerButton::Primary, at, at);
}

fn map(app: &pixelforge::App) -> &Tilemap {
    match &app.open.as_ref().unwrap().doc {
        pixelforge::Doc::Map { m, .. } => m,
        _ => panic!("not a map"),
    }
}

fn layer(m: &Tilemap, name: &str) -> Vec<i32> {
    m.layers.iter().find(|l| l.name == name).map(|l| l.cells.clone()).unwrap_or_default()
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
fn paint_erase_markers_undo_save() {
    let dir = copy_fixtures("paint");
    let mut h = harness(&dir);
    h.get_by_label("fantasy_meadow  ·  fantasy_terrain").click();
    h.run_steps(3);
    let before = map(h.state()).clone();
    // The middle of the canvas (between the file list and the inspector).
    let c = pos2(660.0, 450.0);

    h.get_by_label("water terrain").click();
    h.run_steps(1);
    drag_with(&mut h, PointerButton::Primary, c - vec2(80.0, 0.0), c + vec2(80.0, 40.0));
    let painted = map(h.state()).clone();
    assert_ne!(layer(&painted, "water"), layer(&before, "water"), "the stroke painted water");
    assert!(h.state().open.as_ref().unwrap().unsaved());
    shot(&mut h, "mapedit_water");

    // Right-drag removes what the brush paints (water), nothing else.
    drag_with(&mut h, PointerButton::Secondary, c - vec2(80.0, 0.0), c - vec2(20.0, 0.0));
    let removed = map(h.state()).clone();
    assert_ne!(layer(&removed, "water"), layer(&painted, "water"));
    assert_eq!(layer(&removed, "ground"), layer(&painted, "ground"));

    // A marker: click places a point, then name and props in the form.
    h.get_by_label("Marker").click();
    h.run_steps(1);
    click(&mut h, c + vec2(0.0, -80.0));
    assert_eq!(map(h.state()).markers.len(), before.markers.len() + 1);
    let k = map(h.state()).markers.last().unwrap().clone();
    assert_eq!(k["type"], "spawn");
    assert_eq!(k["shape"], "point");
    // A drag makes a box marker.
    drag_with(&mut h, PointerButton::Primary, c + vec2(40.0, 60.0), c + vec2(100.0, 100.0));
    let k = map(h.state()).markers.last().unwrap().clone();
    assert_eq!(k["shape"], "rect");
    assert!(k["w"].as_f64().unwrap() >= 2.0);
    shot(&mut h, "mapedit_markers");

    // Undo the box marker, then everything; redo once.
    h.get_by_label("Undo").click();
    h.run_steps(2);
    assert_eq!(map(h.state()).markers.len(), before.markers.len() + 1);
    for _ in 0..3 {
        h.get_by_label("Undo").click();
        h.run_steps(2);
    }
    assert_eq!(map(h.state()), &before, "undo all the way back");
    h.get_by_label("Redo").click();
    h.run_steps(2);
    assert_eq!(map(h.state()), &painted);

    h.get_by_label("Save").click();
    h.run_steps(2);
    assert!(!h.state().open.as_ref().unwrap().unsaved());
    let saved = Tilemap::load(&dir.join("maps/fantasy_meadow.json")).unwrap();
    assert_eq!(&saved, &painted, "the file holds the edit");
    h.run_steps(40);
    assert!(!h.state().status.contains("changed on disk"), "our own save doesn't reload");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn iso_rooms_and_erasing() {
    let dir = copy_fixtures("iso");
    let mut h = harness(&dir);
    h.get_by_label("base  ·  iso_base").click();
    h.run_steps(3);
    h.get_by_label("Level 0").click();
    h.run_steps(2);
    let before = map(h.state()).clone();
    let c = pos2(660.0, 450.0);

    // Box + a wall brush builds a room whose walls join up.
    h.get_by_label("Box").click();
    let set = "brick"; // the fixture's wall set
    h.get_by_label(&format!("{set} west wall")).click();
    h.run_steps(1);
    drag_with(&mut h, PointerButton::Primary, c + vec2(-60.0, 40.0), c + vec2(60.0, 100.0));
    let m = map(h.state()).clone();
    let (wb, wa) = (layer(&before, "west_wall"), layer(&m, "west_wall"));
    let added = wa.iter().zip(&wb).filter(|(a, b)| a != b).count();
    assert!(added >= 2, "room walls placed ({added} changed)");
    shot(&mut h, "mapedit_iso_room");

    // The eraser takes the top tile under the pointer and stays on that layer.
    h.get_by_label("Erase").click();
    h.run_steps(1);
    let tops = |m: &Tilemap| m.layers.iter().map(|l| l.cells.iter().filter(|&&v| v >= 0).count()).collect::<Vec<_>>();
    let n0 = tops(&m);
    drag_with(&mut h, PointerButton::Primary, c + vec2(0.0, -40.0), c + vec2(30.0, -40.0));
    let n1 = tops(map(h.state()));
    assert_ne!(n0, n1, "something was erased");
    assert_eq!(n0.iter().zip(&n1).filter(|(a, b)| a != b).count(), 1, "only one layer changed");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mark_solid_terrain_and_export() {
    let dir = copy_fixtures("export");
    let mut h = harness(&dir);
    h.get_by_label("fantasy_terrain  ·  tileset").click();
    h.run_steps(3);
    h.get_by_label("Game properties").click();
    h.run_steps(2);
    h.get_by_label("water blocks movement").click();
    h.run_steps(2);
    shot(&mut h, "tileset_game_props");
    h.get_by_label("Save").click();
    h.run_steps(2);
    let ts = pixelforge_core::Sprite::load(&dir.join("fantasy_terrain.json")).unwrap();
    assert_eq!(ts.extra["terrain_props"]["water"]["solid"], true);

    let out = dir.join("game");
    h.state_mut().export_dir = Some(out.clone());
    h.get_by_label("Export game").click();
    h.run_steps(2);
    let status = h.state().status.clone();
    assert!(status.starts_with("Exported 3 maps"), "{status}");
    assert!(!status.contains("fantasy_terrain: nothing blocks"), "{status}");
    let map: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(out.join("maps/fantasy_meadow.json")).unwrap()).unwrap();
    assert!(map["levels"][0]["solid"].as_array().unwrap().iter().any(|v| v == 1), "water cells are solid");
    let _ = std::fs::remove_dir_all(&dir);
}
