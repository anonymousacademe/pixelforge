//! `pixelforge-cli pixelize` end to end, on the pixelize fixtures, into a temporary folder.

use std::path::{Path, PathBuf};
use std::process::Command;

use pixelforge_core::Sprite;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/pixelize").join(name)
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pf-cli-pixelize-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn cli(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_pixelforge-cli")).arg("--dir").arg(dir).arg("pixelize").args(args).output().unwrap();
    (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

#[test]
fn single_image_with_preset_and_palette() {
    let dir = tmp("single");
    let src = fixture("illustration_gradient.png");
    let (ok, out) = cli(&dir, &[src.to_str().unwrap(), "--preset", "char16x24", "--palette", "endesga-32", "--preview", dir.join("p.png").to_str().unwrap()]);
    assert!(ok, "{out}");
    assert!(out.contains("background removed"), "{out}");
    let s = Sprite::load(&dir.join("illustration_gradient.json")).unwrap();
    assert_eq!((s.width, s.height, s.palette.len()), (16, 24, 32));
    assert!(dir.join("p.png").exists());
    // Exists now: refused without --force.
    let (ok, out) = cli(&dir, &[src.to_str().unwrap(), "--preset", "char16x24"]);
    assert!(!ok && out.contains("--force"), "{out}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sheet_and_batch() {
    let dir = tmp("sheet");
    let (ok, out) = cli(&dir, &[fixture("sheet_four.png").to_str().unwrap(), "-o", dir.join("walk.json").to_str().unwrap(), "--slice", "auto", "--size", "16x24", "--outline", "darkest"]);
    assert!(ok, "{out}");
    let s = Sprite::load(&dir.join("walk.json")).unwrap();
    assert_eq!((s.width, s.height, s.frame_count()), (16, 24, 4));
    assert_eq!(s.name, "walk");

    let (ok, out) = cli(&dir, &[fixture("texture_grass.png").to_str().unwrap(), "-o", dir.join("tiles.json").to_str().unwrap(), "--preset", "tile16", "--slice", "grid:2x2", "--tiles", "2", "--ramp", "grass=#265c42,#3e8948,#63c74d:2,5,2"]);
    assert!(ok, "{out}");
    let s = Sprite::load(&dir.join("tiles.json")).unwrap();
    assert_eq!((s.width, s.height, s.tile_size, s.palette.len()), (32, 32, Some([16, 16]), 3));

    let batch = dir.join("batch");
    std::fs::create_dir_all(&batch).unwrap();
    let (ok, out) = cli(&dir, &[fixture("true_hero_x4.png").to_str().unwrap(), fixture("grid_hero_11_3.png").to_str().unwrap(), "-o", batch.to_str().unwrap(), "--source", "true-pixels", "--native"]);
    assert!(ok, "{out}");
    assert!(out.contains("exact pixel art at 4x"), "{out}");
    assert!(out.contains("not exact pixel art"), "{out}");
    assert_eq!(Sprite::load(&batch.join("true_hero_x4.json")).unwrap().width, 13);
    assert!(batch.join("grid_hero_11_3.json").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn bad_flags_fail_cleanly() {
    let dir = tmp("bad");
    let src = fixture("true_hero_x4.png");
    for args in [vec!["--preset", "huge"], vec!["--source", "photo"], vec!["--palette", "project"], vec!["--slice", "rows"], vec!["--size", "16"]] {
        let mut a = vec![src.to_str().unwrap()];
        a.extend(args.iter().copied());
        let (ok, out) = cli(&dir, &a);
        assert!(!ok && out.starts_with("error:"), "{args:?}: {out}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}
