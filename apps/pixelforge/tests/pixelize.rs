//! Import images through the pixelize dialog off-screen: a character, a re-run on the open
//! sprite, the project palette, a sheet sliced into frames, and a pixel-styled image's grid.
//! Works on a temporary copy of the fixtures, never on real art.

use std::path::{Path, PathBuf};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use pixelforge::importer::{PaletteChoice, SliceChoice};
use pixelforge_core::Sprite;
use pixelforge_core::pixelize::{Outline, Recipe, SourceKind, Target, presets};

fn copy_fixtures() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    let dst = std::env::temp_dir().join(format!("pixelforge-pixelize-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dst);
    for (from, to) in [("art", ""), ("art/maps", "maps"), ("pixelize", "sources")] {
        std::fs::create_dir_all(dst.join(to)).unwrap();
        for e in std::fs::read_dir(root.join(from)).unwrap() {
            let p = e.unwrap().path();
            if p.is_file() {
                std::fs::copy(&p, dst.join(to).join(p.file_name().unwrap())).unwrap();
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

fn open_sprite(app: &pixelforge::App) -> &Sprite {
    match &app.open.as_ref().expect("a document is open").doc {
        pixelforge::Doc::Sprite { s, .. } => s,
        _ => panic!("not a sprite"),
    }
}

fn result(app: &pixelforge::App) -> &Sprite {
    let imp = app.import.as_ref().expect("the dialog is open");
    match &imp.result {
        Some(Ok(r)) => &r.sprite,
        other => panic!("no result: {:?}", other.as_ref().map(|r| r.as_ref().err())),
    }
}

/// Change the dialog's settings the way its controls would, and let it re-run.
fn set(h: &mut Harness<pixelforge::App>, f: impl FnOnce(&mut pixelforge::importer::Import)) {
    let imp = h.state_mut().import.as_mut().expect("the dialog is open");
    f(imp);
    imp.changed();
    h.run_steps(3);
}

#[test]
fn import_rerun_palette_and_sheets() {
    let dir = copy_fixtures();
    let mut h = Harness::builder()
        .with_size([1400.0, 860.0])
        .wgpu()
        .build_eframe(|cc| pixelforge::App::new(&cc.egui_ctx, Some(dir.clone())));
    h.run_steps(3);

    // A character on a gradient backdrop: the default is a 16×24 RPG character with an outline.
    h.state_mut().start_import(&dir.join("sources/illustration_gradient.png"));
    h.run_steps(3);
    let s = result(h.state());
    assert_eq!((s.width, s.height), (16, 24));
    assert!(s.palette.len() <= 17);
    shot(&mut h, "import_character");
    h.get_by_label("Create sprite").click();
    h.run_steps(4);
    assert!(h.state().import.is_none());
    let saved = Sprite::load(&dir.join("illustration_gradient.json")).unwrap();
    assert_eq!(open_sprite(h.state()).name, "illustration_gradient");
    let recipe = Recipe::of(&saved).expect("the settings are stored in the sprite");
    assert_eq!(recipe.source, "sources/illustration_gradient.png");

    // Re-run with the same settings, change the outline, apply: an undoable edit of the open sprite.
    h.get_by_label("Re-run pixelize…").click();
    h.run_steps(3);
    assert!(h.state().import.as_ref().unwrap().replace);
    assert_eq!(result(h.state()).cels, saved.cels, "same settings, same result");
    set(&mut h, |i| i.recipe.options.outline = Outline::None);
    h.get_by_label("Apply").click();
    h.run_steps(3);
    assert!(h.state().open.as_ref().unwrap().unsaved());
    assert_ne!(open_sprite(h.state()).cels, saved.cels);
    assert_eq!(Recipe::of(open_sprite(h.state())).unwrap().options.outline, Outline::None);
    h.get_by_label("Undo").click();
    h.run_steps(2);
    assert_eq!(open_sprite(h.state()).cels, saved.cels);

    // This sprite's palette becomes the project palette; a later import locks to it.
    h.get_by_label("Use this sprite's palette").click();
    h.run_steps(2);
    let project = presets::project_palette(&dir).unwrap().expect("project palette written");
    assert_eq!(project, saved.palette);
    h.state_mut().start_import(&dir.join("sources/true_hero_x4.png"));
    h.run_steps(3);
    assert_eq!(h.state().import.as_ref().unwrap().palette, PaletteChoice::Project);
    set(&mut h, |i| {
        i.recipe.options.source = SourceKind::TruePixels;
        i.recipe.options.target = Target::Native;
        i.recipe.options.outline = Outline::None;
    });
    let s = result(h.state());
    assert_eq!((s.width, s.height), (13, 17));
    assert!(s.palette.iter().all(|c| project.contains(c)), "only project colours");
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert!(h.state().import.is_none());

    // A sheet of four characters on a gradient, cut on the gaps: four frames, one palette.
    h.state_mut().start_import(&dir.join("sources/sheet_four.png"));
    h.run_steps(3);
    set(&mut h, |i| {
        i.slicing = SliceChoice::Auto { gap: 4 };
        i.palette = PaletteChoice::Own(16);
        i.name = "walk".into();
    });
    let s = result(h.state());
    assert_eq!((s.width, s.height, s.frame_count()), (16, 24, 4));
    shot(&mut h, "import_sheet");
    h.get_by_label("Create sprite").click();
    h.run_steps(4);
    let walk = Sprite::load(&dir.join("walk.json")).unwrap();
    assert_eq!(walk.frame_count(), 4);
    assert!(h.state().docs.iter().any(|d| d.name == "walk"));

    // Fake pixel art: the grid is found and drawn over the source; one pixel per cell.
    h.state_mut().start_import(&dir.join("sources/grid_hero_11_3.png"));
    h.run_steps(3);
    set(&mut h, |i| {
        i.recipe.options.source = SourceKind::PixelStyled;
        i.recipe.options.target = Target::Native;
        i.recipe.options.outline = Outline::None;
        i.palette = PaletteChoice::Own(32);
    });
    let imp = h.state().import.as_ref().unwrap();
    let grid = imp.result.as_ref().unwrap().as_ref().unwrap().grid.expect("grid detected");
    assert!(grid.used && (grid.grid.period - 11.3).abs() < 0.2, "{grid:?}");
    shot(&mut h, "import_grid");

    let _ = std::fs::remove_dir_all(&dir);
}
