//! Draw on a sprite with the mouse off-screen, undo/redo, save, and check the file.
//! Works on a temporary copy of the fixtures, never on real art.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Event, PointerButton, Pos2, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use pixelforge_core::Sprite;

fn copy_fixtures() -> PathBuf {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/art");
    let dst = std::env::temp_dir().join(format!("pixelforge-edit-{}", std::process::id()));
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

fn button(h: &mut Harness<pixelforge::App>, pos: Pos2, b: PointerButton, pressed: bool) {
    h.event(Event::PointerButton { pos, button: b, pressed, modifiers: egui::Modifiers::NONE });
    h.run_steps(1);
}

fn drag(h: &mut Harness<pixelforge::App>, from: Pos2, to: Pos2) {
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    button(h, from, PointerButton::Primary, true);
    for i in 1..=8 {
        h.event(Event::PointerMoved(from + (to - from) * (i as f32 / 8.0)));
        h.run_steps(1);
    }
    button(h, to, PointerButton::Primary, false);
}

fn pixels(app: &pixelforge::App) -> Vec<u8> {
    match &app.open.as_ref().unwrap().doc {
        pixelforge::Doc::Sprite { s, ed, .. } => s.cels[ed.layer][0].pixels.clone(),
        _ => panic!("not a sprite"),
    }
}

#[test]
fn draw_undo_redo_save() {
    let dir = copy_fixtures();
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .wgpu()
        .build_eframe(|cc| pixelforge::App::new(&cc.egui_ctx, Some(dir.clone())));
    h.run_steps(3);
    h.get_by_label("slime").click();
    h.run_steps(3);
    let before = pixels(h.state());

    // The image is fitted to the middle of the canvas; draw a line across its center.
    h.get_by_label("Pencil").click();
    h.run_steps(1);
    let c = pos2(620.0, 400.0);
    drag(&mut h, c - egui::vec2(120.0, 0.0), c + egui::vec2(120.0, 30.0));
    let drawn = pixels(h.state());
    assert_ne!(drawn, before, "the stroke changed pixels");
    assert!(h.state().open.as_ref().unwrap().unsaved());

    // A rectangle with the second color (transparent by default) erases a box.
    h.get_by_label("Rectangle").click();
    h.run_steps(1);
    h.event(Event::PointerMoved(c));
    h.run_steps(1);
    button(&mut h, c, PointerButton::Secondary, true);
    h.event(Event::PointerMoved(c + egui::vec2(60.0, 60.0)));
    h.run_steps(1);
    button(&mut h, c + egui::vec2(60.0, 60.0), PointerButton::Secondary, false);
    let boxed = pixels(h.state());
    assert_ne!(boxed, drawn);

    h.get_by_label("Undo").click();
    h.run_steps(2);
    assert_eq!(pixels(h.state()), drawn);
    h.get_by_label("Undo").click();
    h.run_steps(2);
    assert_eq!(pixels(h.state()), before);
    h.get_by_label("Redo").click();
    h.run_steps(2);
    assert_eq!(pixels(h.state()), drawn);
    let img = h.render().expect("render");
    let shots = std::env::var("PF_SHOTS").unwrap_or_else(|_| std::env::temp_dir().join("pixelforge-ui").display().to_string());
    std::fs::create_dir_all(&shots).unwrap();
    img.save(Path::new(&shots).join("edit_slime.png")).unwrap();

    h.get_by_label("Save").click();
    h.run_steps(2);
    assert!(!h.state().open.as_ref().unwrap().unsaved());
    let saved = Sprite::load(&dir.join("slime.json")).unwrap();
    let layer = match &h.state().open.as_ref().unwrap().doc {
        pixelforge::Doc::Sprite { ed, .. } => ed.layer,
        _ => unreachable!(),
    };
    assert_eq!(saved.cels[layer][0].pixels, drawn, "the file holds what was drawn");

    // Saving our own file doesn't count as an outside change, so nothing reloads or warns.
    h.run_steps(40);
    assert!(!h.state().status.contains("changed on disk"));

    // An outside edit while there are unsaved changes is not silently loaded over them.
    drag(&mut h, c, c + egui::vec2(0.0, 80.0));
    let mine = pixels(h.state());
    std::thread::sleep(std::time::Duration::from_millis(20));
    let mut other = saved.clone();
    other.name = "slime".into();
    other.save(&dir.join("slime.json")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(600));
    h.run_steps(5);
    assert_eq!(pixels(h.state()), mine);

    let _ = std::fs::remove_dir_all(&dir);
}
