//! The Generate dialog off-screen with a fake provider (spends nothing), on a temporary copy of
//! the RPG demo's art: balance, generate, ask-first above the limit, open the result, and
//! Regenerate from the Assets view.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use pixelforge_core::generate::convert;
use pixelforge_core::generate::{Provenance, Request};
use pixelforge_core::pixelize::RgbaImage;
use pixelforge_core::{Rgba, Sprite};
use pixelforge_gen::{Balance, Generated, Progress, Provider};

struct Fake {
    left: Arc<Mutex<f64>>,
    calls: Arc<AtomicU32>,
}

impl Provider for Fake {
    fn id(&self) -> &str {
        "pixellab"
    }
    fn balance(&self) -> pixelforge_gen::Result<Balance> {
        Ok(Balance { generations: *self.left.lock().unwrap(), total: 2000.0, plan: "Fake plan".into(), usd: 0.0 })
    }
    fn generate(&self, req: &Request, name: &str, _: Option<&Sprite>, palette: Option<&[Rgba]>, _: Option<&RgbaImage>, p: &mut dyn Progress) -> pixelforge_gen::Result<Generated> {
        p.say("Making it");
        self.calls.fetch_add(1, Ordering::Relaxed);
        *self.left.lock().unwrap() -= req.estimate();
        let mut img = RgbaImage::new(16, 16);
        for y in 4..16 {
            for x in 4..12 {
                img.put(x, y, [200, 40, 40, 255]);
            }
        }
        Ok(Generated { sprite: convert::image_sprite(name, &img, palette), ids: serde_json::json!({}), candidates: Vec::new() })
    }
}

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

fn shot(h: &mut Harness<pixelforge::App>, name: &str) {
    let img = h.render().expect("render");
    let dir = std::env::var("PF_SHOTS").unwrap_or_else(|_| std::env::temp_dir().join("pixelforge-ui").display().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    img.save(Path::new(&dir).join(format!("{name}.png"))).unwrap();
}

/// Run frames until `done` (the worker is a real thread).
fn until(h: &mut Harness<pixelforge::App>, done: impl Fn(&pixelforge::App) -> bool) {
    for _ in 0..200 {
        h.run_steps(1);
        if done(h.state()) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("timed out; status: {}", h.state().status);
}

#[test]
fn generate_confirm_open_and_regenerate() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../game/art");
    let dir: PathBuf = std::env::temp_dir().join(format!("pixelforge-generate-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&src, &dir);
    let left = Arc::new(Mutex::new(100.0));
    let calls = Arc::new(AtomicU32::new(0));
    let d = dir.clone();
    let (l2, c2) = (left.clone(), calls.clone());
    let mut h = Harness::builder().with_size([1400.0, 900.0]).wgpu().build_eframe(move |cc| {
        let mut app = pixelforge::App::new(&cc.egui_ctx, Some(d.clone()));
        let (l, c) = (l2.clone(), c2.clone());
        app.gen_factory = Arc::new(move || Ok(Box::new(Fake { left: l.clone(), calls: c.clone() }) as Box<dyn Provider + Send>));
        app
    });
    h.run_steps(3);

    // Open the dialog: it shows the balance.
    h.get_by_label("Generate…").click();
    until(&mut h, |a| a.generate.as_ref().is_some_and(|g| g.balance.is_some()));
    h.run_steps(2);
    h.get_by_label("Fake plan: 100 of 2000 generations left");
    h.state_mut().generate.as_mut().unwrap().prompt = "a red mushroom with white spots".into();
    h.run_steps(3);
    assert_eq!(h.state().generate.as_ref().unwrap().name, "red_mushroom");
    shot(&mut h, "generate_dialog");
    h.get_by_label("Generate (about 1 generation)").click();
    until(&mut h, |a| a.generate.is_none());
    assert!(dir.join("red_mushroom.json").is_file());
    assert_eq!(h.state().open.as_ref().unwrap().entry.name, "red_mushroom", "the result opens");
    assert!(h.state().status.contains("1 generations used, 99 left"), "{}", h.state().status);
    let s = Sprite::load(&dir.join("red_mushroom.json")).unwrap();
    assert_eq!(Provenance::of(&s).unwrap().request.summary(), "a red mushroom with white spots");

    // A character over the limit asks first.
    h.get_by_label("Generate…").click();
    until(&mut h, |a| a.generate.as_ref().is_some_and(|g| g.balance.is_some()));
    {
        let g = h.state_mut().generate.as_mut().unwrap();
        g.mode = pixelforge::generator::Mode::Character;
        g.prompt = "a tall wizard".into();
        g.directions = 8;
    }
    h.run_steps(3);
    // 2 to create + walk and idle in 5 directions each = 12.
    h.get_by_label("Generate (about 12 generations)").click();
    h.run_steps(2);
    assert!(h.state().generate.as_ref().unwrap().confirm);
    assert_eq!(calls.load(Ordering::Relaxed), 1, "nothing spent before the OK");
    h.get_by_label_contains("more than your limit of 10");
    h.get_by_label("Spend about 12").click();
    until(&mut h, |a| a.generate.is_none());
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    assert!(dir.join("tall_wizard.json").is_file());

    // Regenerate from the Assets view fills the dialog in from the stored request.
    h.get_by_label("Assets").click();
    h.run_steps(4);
    h.get_by_label("sprite red_mushroom").click();
    h.run_steps(3);
    h.get_by_label("Regenerate…").click();
    h.run_steps(3);
    let g = h.state().generate.as_ref().expect("dialog open");
    assert_eq!(g.mode, pixelforge::generator::Mode::Image);
    assert_eq!(g.prompt, "a red mushroom with white spots");
    assert_eq!(g.name, "red_mushroom_2", "a free name for the new version");
    std::fs::remove_dir_all(&dir).unwrap();
}
