//! The PixelLab provider against a fake PixelLab: every mode end to end through `run`, with
//! job polling, image URLs, the one-job-at-a-time fallback, the ledger and provenance. Spends
//! nothing.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use pixelforge_core::generate::{self, Provenance, Request};
use pixelforge_core::{Sprite, assets};
use pixelforge_gen::{Error, PixelLab, Result, Transport, run};
use serde_json::{Value, json};

#[derive(Default)]
struct State {
    generations: f64,
    /// Job id → polls left before it completes, and its final last_response.
    jobs: HashMap<String, (u32, Value)>,
    posts: Vec<(String, Value)>,
    /// Refuse multi-direction animate-character calls (like a plan allowing one job at a time).
    one_at_a_time: bool,
    next: u32,
    fail_jobs: bool,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<State>>);

/// A w×h figure: a filled rectangle with a darker bottom row (feet), shaded by `shade`.
fn figure(w: usize, h: usize, shade: u8) -> Vec<u8> {
    let mut img = pixelforge_render::Image::new(w, h);
    for y in h / 4..h - 1 {
        for x in w / 3..w - w / 3 {
            img.put(x, y, [shade, 80, 60, 255]);
        }
    }
    for x in w / 3..w - w / 3 {
        img.put(x, h - 1, [20, 20, 30, 255]);
    }
    img.put(w - w / 3, h / 2, [shade, 80, 60, 255]); // a hand on one side
    img.png_bytes().unwrap()
}

fn b64(bytes: &[u8]) -> Value {
    json!({"type": "base64", "base64": base64::engine::general_purpose::STANDARD.encode(bytes), "format": "png"})
}

fn wang_tile(n: u8) -> (Vec<u8>, Value) {
    let corners = [n & 1 != 0, n & 2 != 0, n & 4 != 0, n & 8 != 0];
    let mut img = pixelforge_render::Image::new(16, 16);
    let f = |b: bool| if b { 1.0 } else { 0.0 };
    for y in 0..16 {
        for x in 0..16 {
            let (u, w) = ((x as f64 + 0.5) / 16.0, (y as f64 + 0.5) / 16.0);
            let v = (1.0 - u) * (1.0 - w) * f(corners[0]) + u * (1.0 - w) * f(corners[1]) + (1.0 - u) * w * f(corners[2]) + u * w * f(corners[3]);
            img.put(x, y, if v > 0.5 { [40, 60, 200, 255] } else { [40, 160, 40, 255] });
        }
    }
    let name = |b: bool| if b { "lower" } else { "upper" };
    (img.png_bytes().unwrap(), json!({"NW": name(corners[0]), "NE": name(corners[1]), "SW": name(corners[2]), "SE": name(corners[3])}))
}

impl Fake {
    fn new(generations: f64) -> Fake {
        let f = Fake::default();
        f.0.lock().unwrap().generations = generations;
        f
    }

    fn job(st: &mut State, cost: f64, last: Value) -> String {
        st.next += 1;
        st.generations -= cost;
        let id = format!("job{}", st.next);
        st.jobs.insert(id.clone(), (2, last));
        id
    }
}

impl Transport for Fake {
    fn get(&self, path: &str) -> Result<Vec<u8>> {
        let mut st = self.0.lock().unwrap();
        if let Some(rest) = path.strip_prefix("https://img.test/") {
            // rot/<dir>.png or anim/<tag>/<dir>/<i>.png
            let shade = 100 + (rest.len() % 7) as u8 * 20;
            return Ok(figure(32, 32, shade));
        }
        let v = if path == "/balance" {
            json!({"credits": {"type": "usd", "usd": 0.0}, "subscription": {"type": "generations", "status": "active", "plan": "Tier 1", "generations": st.generations, "total": 2000.0}})
        } else if let Some(id) = path.strip_prefix("/background-jobs/") {
            let fail = st.fail_jobs;
            let (left, last) = st.jobs.get_mut(id).expect("known job");
            if *left > 0 {
                *left -= 1;
                json!({"id": id, "status": "processing", "created_at": "now"})
            } else if fail {
                json!({"id": id, "status": "failed", "created_at": "now", "last_response": {"detail": "content filter"}})
            } else {
                json!({"id": id, "status": "completed", "created_at": "now", "last_response": last})
            }
        } else if path.starts_with("/tilesets/") {
            let tiles: Vec<Value> = (0..16u8)
                .map(|n| {
                    let (png, corners) = wang_tile(n);
                    json!({"id": format!("t{n}"), "name": "x", "image": b64(&png), "corners": corners})
                })
                .collect();
            json!({"tileset": {"total_tiles": 16, "tile_size": {"width": 16, "height": 16}, "terrain_types": ["lower", "upper"], "tiles": tiles}, "metadata": {"terrain_ids": {"lower": "painted-id", "upper": "grass-id"}}})
        } else if path.starts_with("/characters/") {
            let walk: Vec<Value> = ["south", "north", "west"]
                .iter()
                .map(|d| json!({"direction": d, "frame_count": 4, "frames": (0..4).map(|i| format!("https://img.test/anim/walk/{d}/{i}.png")).collect::<Vec<_>>()}))
                .collect();
            json!({
                "id": "c1", "name": "knight", "status": "completed",
                "rotation_urls": {"south": "https://img.test/rot/s.png", "north": "https://img.test/rot/n.png", "west": "https://img.test/rot/w.png", "east": "https://img.test/rot/e.png"},
                "animations": [{"animation_type": "walking", "display_name": "walk", "animation_group_id": "g1", "directions": walk}],
            })
        } else {
            return Err(Error::Http { provider: "fake".into(), status: 404, message: path.into() });
        };
        Ok(serde_json::to_vec(&v).unwrap())
    }

    fn post(&self, path: &str, body: &Value) -> Result<Value> {
        let mut st = self.0.lock().unwrap();
        st.posts.push((path.into(), body.clone()));
        Ok(match path {
            "/create-image-pixen" => {
                st.generations -= 1.0;
                json!({"image": b64(&figure(32, 32, 160)), "usage": {"type": "generations", "generations": 1}})
            }
            "/create-tileset" => {
                let job = Fake::job(&mut st, 1.0, json!({}));
                json!({"background_job_id": job, "tileset_id": "ts1", "status": "processing"})
            }
            "/create-character-v3" => {
                let job = Fake::job(&mut st, 2.0, json!({}));
                json!({"background_job_id": job, "character_id": "c1", "status": "processing"})
            }
            "/animate-character" => {
                let dirs = body["directions"].as_array().unwrap().len();
                if st.one_at_a_time && dirs > 1 {
                    return Err(Error::Http { provider: "PixelLab".into(), status: 403, message: "one generation at a time".into() });
                }
                let jobs: Vec<String> = (0..dirs).map(|_| Fake::job(&mut st, 1.0, json!({}))).collect();
                json!({"background_job_ids": jobs, "directions": body["directions"], "animation_group_id": "g1", "status": "processing"})
            }
            "/map-objects" => {
                let png = base64::engine::general_purpose::STANDARD.encode(figure(96, 96, 140));
                let job = Fake::job(&mut st, 1.0, json!({"image": png, "status": "completed"}));
                json!({"background_job_id": job, "object_id": "o1", "status": "queued"})
            }
            "/create-tileset-sidescroller" => {
                let job = Fake::job(&mut st, 1.0, json!({}));
                json!({"background_job_id": job, "tileset_id": "side1", "status": "processing"})
            }
            "/generate-image-v2" => {
                // Four candidates; the first fills the canvas (a background the checks flag).
                let mut bg = pixelforge_render::Image::new(32, 32);
                for y in 0..32 {
                    for x in 0..32 {
                        bg.put(x, y, [90, 90, 90, 255]);
                    }
                }
                let mut imgs = vec![b64(&bg.png_bytes().unwrap())];
                imgs.extend((0..3).map(|i| b64(&figure(32, 32, 120 + i * 30))));
                let job = Fake::job(&mut st, 10.0, json!({"images": imgs}));
                json!({"background_job_id": job, "status": "processing"})
            }
            "/create-image-pro-flash" => {
                let job = Fake::job(&mut st, 5.0, json!({"images": [b64(&figure(32, 32, 170))]}));
                json!({"background_job_id": job, "image_id": "i1", "status": "processing"})
            }
            "/animate-pixminimax" => {
                let frames: Vec<Value> = (0..4).map(|i| b64(&figure(32, 32, 100 + i * 30))).collect();
                let job = Fake::job(&mut st, 1.0, json!({"images": frames}));
                json!({"background_job_id": job})
            }
            _ => return Err(Error::Http { provider: "fake".into(), status: 404, message: path.into() }),
        })
    }
}

fn provider(f: &Fake) -> PixelLab {
    let mut p = PixelLab::with(Box::new(f.clone()));
    p.poll_every = Duration::ZERO;
    p
}

fn workspace(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pixelforge-gen-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("maps")).unwrap();
    d
}

fn quiet() -> impl FnMut(&str) {
    |_: &str| {}
}

fn image_req() -> Request {
    Request::Image { prompt: "wooden chest".into(), width: 32, height: 32, view: "high top-down".into(), outline: "single color black outline".into(), detail: "medium detail".into(), transparent: true, role: None, quality: Default::default(), style_from: vec![], seed: Some(7) }
}

#[test]
fn image_is_saved_with_provenance_and_logged() {
    let ws = workspace("image");
    let fake = Fake::new(100.0);
    let r = run(&provider(&fake), &ws, "chest", &image_req(), &mut quiet()).unwrap();
    assert_eq!((r.estimate, r.used, r.left), (1.0, Some(1.0), Some(99.0)));
    let s = Sprite::load(&ws.join("chest.json")).unwrap();
    assert_eq!((s.width, s.height), (32, 32));
    let p = Provenance::of(&s).unwrap();
    assert_eq!(p.provider, "pixellab");
    assert_eq!(p.request, image_req());
    let meta = assets::Meta::of(&s.extra);
    assert_eq!(meta.source, "PixelLab");
    assert_eq!(meta.terms, generate::PIXELLAB_TERMS);
    assert!(s.extra["slices"][0]["name"] == "pivot");
    let body = fake.0.lock().unwrap().posts[0].1.clone();
    assert_eq!(body["image_size"]["width"], 32);
    assert_eq!(body["seed"], 7);
    let log = generate::ledger(&ws);
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].used, Some(1.0));
    // The name is taken now: refused before anything is spent.
    let before = fake.0.lock().unwrap().posts.len();
    assert!(run(&provider(&fake), &ws, "chest", &image_req(), &mut quiet()).is_err());
    assert_eq!(fake.0.lock().unwrap().posts.len(), before);
}

#[test]
fn character_with_walk_and_mirrored_east() {
    let ws = workspace("character");
    for one_at_a_time in [false, true] {
        let fake = Fake::new(100.0);
        fake.0.lock().unwrap().one_at_a_time = one_at_a_time;
        let req = Request::Character {
            prompt: "a knight in silver armour".into(),
            size: 32,
            view: "low top-down".into(),
            outline: "single color black outline".into(),
            detail: "medium detail".into(),
            directions: 4,
            animations: vec!["walking".into()],
            frames: 4,
            mirror_east: true,
            seed: None,
        };
        let name = if one_at_a_time { "knight_b" } else { "knight" };
        let mut said = Vec::new();
        let r = run(&provider(&fake), &ws, name, &req, &mut |m: &str| said.push(m.to_string())).unwrap();
        assert_eq!(r.used, Some(5.0), "2 for the character, 1 per direction (south, north, west)");
        assert_eq!(r.estimate, 2.0 + 3.0);
        let s = Sprite::load(&ws.join(format!("{name}.json"))).unwrap();
        let tags: Vec<&str> = s.tags.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(tags, ["idle_down", "idle_up", "idle_left", "idle_right", "walk_down", "walk_up", "walk_left", "walk_right"]);
        assert!(said.iter().any(|m| m.starts_with("Making the walk animation")), "{said:?}");
        let anim_posts: Vec<Value> = fake.0.lock().unwrap().posts.iter().filter(|(p, _)| p == "/animate-character").map(|(_, b)| b.clone()).collect();
        if one_at_a_time {
            // The refused 3-direction call, then one per direction in the same group.
            assert_eq!(anim_posts.len(), 4);
            assert_eq!(anim_posts[3]["animation_group_id"], "g1");
        } else {
            assert_eq!(anim_posts.len(), 1);
            assert_eq!(anim_posts[0]["directions"], json!(["south", "north", "west"]));
        }
        assert_eq!(Provenance::of(&s).unwrap().ids["character"], "c1");
    }
}

#[test]
fn tileset_becomes_a_terrain_with_collision() {
    let ws = workspace("tileset");
    let fake = Fake::new(10.0);
    let req = Request::Tileset { base: "short grass".into(), painted: "pond water".into(), terrain_name: "water".into(), tile: 16, base_walkable: true, painted_walkable: false, into: None, side: false, quality: Default::default(), style_from: vec![], seed: None };
    run(&provider(&fake), &ws, "pond", &req, &mut quiet()).unwrap();
    let s = Sprite::load(&ws.join("pond.json")).unwrap();
    assert_eq!(s.tile_size, Some([16, 16]));
    assert_eq!(s.terrains[0].name, "water");
    assert_eq!(s.extra["terrain_props"]["water"]["solid"], true);
    assert_eq!(assets::Meta::of(&s.extra).tags, ["terrain"]);
    let body = fake.0.lock().unwrap().posts[0].1.clone();
    assert_eq!((body["lower_description"].as_str(), body["upper_description"].as_str()), (Some("pond water"), Some("short grass")));
}

#[test]
fn animate_a_workspace_sprite() {
    let ws = workspace("animate");
    let fake = Fake::new(10.0);
    run(&provider(&fake), &ws, "slime", &image_req(), &mut quiet()).unwrap();
    let req = Request::Animate { sprite: "slime".into(), frame: 0, pose: None, motion: "bouncing".into(), tag: "idle".into(), frames: 4, seed: None };
    run(&provider(&fake), &ws, "slime_idle", &req, &mut quiet()).unwrap();
    let s = Sprite::load(&ws.join("slime_idle.json")).unwrap();
    assert_eq!(s.frame_count(), 4);
    assert_eq!(s.tags[0].name, "idle");
    let body = fake.0.lock().unwrap().posts.last().unwrap().1.clone();
    assert!(body["first_frame"]["base64"].as_str().unwrap().len() > 50, "the frame is sent as PNG");
}

#[test]
fn failures_are_logged_and_save_nothing() {
    let ws = workspace("fail");
    let fake = Fake::new(10.0);
    fake.0.lock().unwrap().fail_jobs = true;
    let req = Request::Tileset { base: "grass".into(), painted: "lava".into(), terrain_name: "lava".into(), tile: 16, base_walkable: true, painted_walkable: false, into: None, side: false, quality: Default::default(), style_from: vec![], seed: None };
    let e = run(&provider(&fake), &ws, "lava", &req, &mut quiet()).unwrap_err().to_string();
    assert!(e.contains("content filter"), "{e}");
    assert!(!ws.join("lava.json").exists());
    let log = generate::ledger(&ws);
    assert_eq!(log[0].error.as_deref(), Some(e.as_str()));
    // Not enough generations: refused before spending.
    let poor = Fake::new(3.0);
    let big = Request::Character { prompt: "x".into(), size: 32, view: "side".into(), outline: "lineless".into(), detail: "low detail".into(), directions: 4, animations: vec!["walking".into()], frames: 8, mirror_east: true, seed: None };
    assert!(run(&provider(&poor), &ws, "x", &big, &mut quiet()).unwrap_err().to_string().contains("needs about 5"));
    assert!(poor.0.lock().unwrap().posts.is_empty());
}

#[test]
fn suggested_names_are_free() {
    let ws = workspace("names");
    assert_eq!(pixelforge_gen::suggest_name(&ws, &image_req()), "wooden_chest");
    std::fs::write(ws.join("wooden_chest.json"), "{}").unwrap();
    assert_eq!(pixelforge_gen::suggest_name(&ws, &image_req()), "wooden_chest_2");
    let _ = Path::new("");
}

#[test]
fn style_words_palette_and_a_second_terrain() {
    let ws = workspace("style");
    let style = generate::style::Style { name: "test village".into(), description: "cozy storybook".into(), palette: vec!["#2a6e2a".into(), "#3050c0".into(), "#2a1d14".into()], ..Default::default() };
    style.save(&ws).unwrap();
    let fake = Fake::new(10.0);
    let req = Request::Tileset { base: "short grass".into(), painted: "pond water".into(), terrain_name: "water".into(), tile: 16, base_walkable: true, painted_walkable: false, into: None, side: false, quality: Default::default(), style_from: vec![], seed: None };
    run(&provider(&fake), &ws, "ground", &req, &mut quiet()).unwrap();
    let s = Sprite::load(&ws.join("ground.json")).unwrap();
    // Sent with the style's words, stored without them; locked to the style palette.
    let body = fake.0.lock().unwrap().posts[0].1.clone();
    assert_eq!(body["upper_description"], "short grass, cozy storybook");
    let p = Provenance::of(&s).unwrap();
    assert_eq!(p.request, req);
    assert_eq!(p.style.as_deref(), Some("test village"));
    assert_eq!(p.ids["base_id"], "grass-id");
    assert!(s.palette.iter().all(|c| style.colors().unwrap().contains(c)), "{:?}", s.palette);

    // A path on the same grass: built on the stored base id, added into the same tileset.
    let path = Request::Tileset { base: String::new(), painted: "dirt path".into(), terrain_name: "path".into(), tile: 16, base_walkable: true, painted_walkable: true, into: Some("ground".into()), side: false, quality: Default::default(), style_from: vec![], seed: None };
    assert!(run(&provider(&fake), &ws, "other", &path, &mut quiet()).is_err(), "adding saves into the tileset named");
    run(&provider(&fake), &ws, "ground", &path, &mut quiet()).unwrap();
    let body = fake.0.lock().unwrap().posts.last().unwrap().1.clone();
    assert_eq!(body["upper_base_tile_id"], "grass-id");
    assert!(body.get("upper_walkable").is_none(), "PixelLab refuses walkability for a reused base");
    assert_eq!(body["upper_description"], "short grass, cozy storybook");
    assert_eq!(body["lower_description"], "dirt path, cozy storybook");
    let t = Sprite::load(&ws.join("ground.json")).unwrap();
    assert_eq!(t.terrains.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["water", "path"]);
    assert_eq!(t.extra["terrain_props"]["water"]["solid"], true);
    assert!(t.extra["terrain_props"].get("path").is_none());
    let p = Provenance::of(&t).unwrap();
    assert_eq!(p.request, req, "the tileset keeps its first request");
    assert_eq!(p.added.len(), 1);
    assert_eq!(p.added[0].request, path);
    // Adding the same terrain again is refused before spending.
    let left = fake.0.lock().unwrap().generations;
    assert!(run(&provider(&fake), &ws, "ground", &path, &mut quiet()).is_err());
    assert_eq!(fake.0.lock().unwrap().generations, left);
    std::fs::remove_dir_all(&ws).unwrap();
}

#[test]
fn buildings_are_map_objects() {
    let ws = workspace("building");
    let fake = Fake::new(10.0);
    let style = generate::style::Style { character: 32, ..Default::default() };
    let e = generate::kit::parse("building cottage: thatched cottage", &style).unwrap();
    let r = run(&provider(&fake), &ws, "cottage", &e[0].request, &mut quiet()).unwrap();
    assert!(r.checks.is_empty(), "{:?}", r.checks);
    let (path, body) = fake.0.lock().unwrap().posts[0].clone();
    assert_eq!(path, "/map-objects");
    assert_eq!(body["image_size"]["width"], 96);
    assert_eq!(body["outline"], "single color outline", "map objects have no black outline option");
    let s = Sprite::load(&ws.join("cottage.json")).unwrap();
    assert_eq!(Provenance::of(&s).unwrap().ids["object"], "o1");
    std::fs::remove_dir_all(&ws).unwrap();
}

fn better(quality: generate::Quality, style_from: &[&str]) -> Request {
    let mut r = image_req();
    if let Request::Image { quality: q, style_from: s, prompt, .. } = &mut r {
        *q = quality;
        *s = style_from.iter().map(|n| n.to_string()).collect();
        *prompt = "pile of bones".into();
    }
    r
}

#[test]
fn pro_images_make_candidates_copy_a_style_and_can_be_repicked() {
    let ws = workspace("pro");
    let fake = Fake::new(100.0);
    run(&provider(&fake), &ws, "chest", &image_req(), &mut quiet()).unwrap();
    // A missing reference is refused before anything is spent.
    let err = run(&provider(&fake), &ws, "bones", &better(generate::Quality::Pro, &["altar"]), &mut quiet()).unwrap_err();
    assert!(err.to_string().contains("no sprite called altar"), "{err}");
    assert_eq!(fake.0.lock().unwrap().posts.len(), 1);

    let r = run(&provider(&fake), &ws, "bones", &better(generate::Quality::Pro, &["chest"]), &mut quiet()).unwrap();
    assert_eq!((r.estimate, r.used), (10.0, Some(10.0)));
    assert!(r.checks.is_empty(), "the flagged candidate isn't the one picked: {:?}", r.checks);
    let (path, body) = fake.0.lock().unwrap().posts.last().unwrap().clone();
    assert_eq!(path, "/generate-image-v2");
    assert!(body["style_image"]["image"]["base64"].is_string());
    assert!(body["style_image"]["size"]["width"].as_u64().unwrap() <= 32, "the chest, cropped to what is drawn");
    assert!(body.get("target_palette").is_none(), "the style picture sets the colours");
    assert!(body["description"].as_str().unwrap().contains("high top-down view"));
    assert_eq!(pixelforge_gen::candidates(&ws, "bones").len(), 4);
    let p = Provenance::of(&Sprite::load(&ws.join("bones.json")).unwrap()).unwrap();
    assert_eq!((p.ids["candidates"].as_u64(), p.ids["picked"].as_u64()), (Some(4), Some(1)));

    // Picking another candidate keeps the name, provenance and tags, and runs the checks again.
    let r = pixelforge_gen::pick(&ws, "bones", 0).unwrap();
    assert!(r.checks[0].contains("background"));
    let s = Sprite::load(&ws.join("bones.json")).unwrap();
    let p = Provenance::of(&s).unwrap();
    assert_eq!(p.ids["picked"].as_u64(), Some(0));
    assert!(assets::Meta::of(&s.extra).tags.iter().any(|t| t == generate::check::FLAG));
    pixelforge_gen::pick(&ws, "bones", 2).unwrap();
    assert!(!assets::Meta::of(&Sprite::load(&ws.join("bones.json")).unwrap().extra).tags.iter().any(|t| t == generate::check::FLAG));
    assert!(pixelforge_gen::pick(&ws, "bones", 9).is_err());
    std::fs::remove_dir_all(&ws).unwrap();
}

#[test]
fn flash_takes_one_reference_that_fits_its_canvas() {
    let ws = workspace("flash");
    let fake = Fake::new(100.0);
    let mut cottage = image_req();
    if let Request::Image { role, width, height, .. } = &mut cottage {
        (*role, *width, *height) = (Some("building".into()), 96, 96);
    }
    run(&provider(&fake), &ws, "cottage", &cottage, &mut quiet()).unwrap();
    run(&provider(&fake), &ws, "chest", &image_req(), &mut quiet()).unwrap();
    let err = run(&provider(&fake), &ws, "key", &better(generate::Quality::Flash, &["cottage"]), &mut quiet()).unwrap_err();
    assert!(err.to_string().contains("fits inside its 32×32 canvas"), "{err}");
    let r = run(&provider(&fake), &ws, "key", &better(generate::Quality::Flash, &["cottage", "chest"]), &mut quiet()).unwrap();
    assert_eq!(r.used, Some(5.0));
    let (path, body) = fake.0.lock().unwrap().posts.last().unwrap().clone();
    assert_eq!(path, "/create-image-pro-flash");
    assert!(body["style_image"]["size"]["width"].as_u64().unwrap() <= 32);
    assert!(pixelforge_gen::candidates(&ws, "key").is_empty(), "one image is not a set");
    std::fs::remove_dir_all(&ws).unwrap();
}

#[test]
fn pro_tilesets_send_the_style_picture_or_the_palette() {
    let ws = workspace("protiles");
    let fake = Fake::new(100.0);
    run(&provider(&fake), &ws, "chest", &image_req(), &mut quiet()).unwrap();
    let req = Request::Tileset { base: "flagstones".into(), painted: "lava".into(), terrain_name: "lava".into(), tile: 16, base_walkable: true, painted_walkable: false, into: None, side: false, quality: generate::Quality::Pro, style_from: vec!["chest".into()], seed: None };
    assert_eq!(req.estimate(), 15.0);
    run(&provider(&fake), &ws, "floor", &req, &mut quiet()).unwrap();
    let (_, body) = fake.0.lock().unwrap().posts.last().unwrap().clone();
    assert_eq!(body["mode"], "pro");
    assert!(body["style_image"]["base64"].is_string());
    assert!(body.get("target_palette").is_none(), "PixelLab refuses a palette and a style picture together");
    std::fs::remove_dir_all(&ws).unwrap();
}

#[test]
fn side_view_platforms_and_animating_from_a_pose() {
    let ws = workspace("side");
    let fake = Fake::new(100.0);
    let req = Request::Tileset { base: "grass".into(), painted: "stone bricks".into(), terrain_name: "ground".into(), tile: 16, base_walkable: true, painted_walkable: false, into: None, side: true, quality: Default::default(), style_from: vec![], seed: None };
    run(&provider(&fake), &ws, "platforms", &req, &mut quiet()).unwrap();
    let (path, body) = fake.0.lock().unwrap().posts.last().unwrap().clone();
    assert_eq!(path, "/create-tileset-sidescroller");
    assert_eq!((body["lower_description"].as_str(), body["transition_description"].as_str(), body["transition_size"].as_f64()), (Some("stone bricks"), Some("grass"), Some(0.25)));
    let s = Sprite::load(&ws.join("platforms.json")).unwrap();
    assert_eq!(s.terrains[0].name, "ground");
    assert_eq!(s.extra["terrain_props"]["ground"]["solid"], json!(true), "platforms are solid: {:?}", s.extra.get("terrain_props"));

    // A two-direction character, then a jump animated from its right-facing frame.
    let hero = Request::Character { prompt: "knight".into(), size: 32, view: "side".into(), outline: String::new(), detail: String::new(), directions: 2, animations: vec!["walking".into()], frames: 8, mirror_east: true, seed: None };
    run(&provider(&fake), &ws, "hero", &hero, &mut quiet()).unwrap();
    let (_, body) = fake.0.lock().unwrap().posts.last().unwrap().clone();
    assert_eq!(body["directions"], json!(["west"]));
    let h = Sprite::load(&ws.join("hero.json")).unwrap();
    let names: Vec<&str> = h.tags.iter().map(|t| t.name.as_str()).collect();
    assert!(names.contains(&"walk_left") && names.contains(&"walk_right") && !names.iter().any(|n| n.ends_with("_down")), "{names:?}");
    let jump = Request::Animate { sprite: "hero".into(), frame: 0, pose: Some("idle_right".into()), motion: "jumps".into(), tag: "jump".into(), frames: 4, seed: None };
    run(&provider(&fake), &ws, "hero_jump", &jump, &mut quiet()).unwrap();
    let mut bad = jump.clone();
    if let Request::Animate { pose, .. } = &mut bad {
        *pose = Some("fly_right".into());
    }
    let err = run(&provider(&fake), &ws, "hero_fly", &bad, &mut quiet()).unwrap_err();
    assert!(err.to_string().contains("no animation called fly_right"), "{err}");
    std::fs::remove_dir_all(&ws).unwrap();
}
