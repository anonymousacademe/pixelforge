//! PixelLab (https://api.pixellab.ai/v2): images (pixen; Pro and Pro Flash for better ones that
//! can copy the look of a style picture), characters (v3 + template animations), two-terrain
//! tilesets (standard or pro), and animating a frame (PixMiniMax).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use base64::Engine;
use pixelforge_core::generate::convert::{self, Clips, WangTile};
use pixelforge_core::generate::{Quality, Request, animation_tag, character_directions};
use pixelforge_core::pixelize::RgbaImage;
use pixelforge_core::{Rgba, Sprite};
use serde_json::{Value, json};

use crate::{Balance, Error, Generated, Http, Progress, Provider, Result, Transport, decode};

pub const API: &str = "https://api.pixellab.ai/v2";

pub struct PixelLab {
    t: Box<dyn Transport>,
    /// Time between job status checks.
    pub poll_every: Duration,
    /// Give up on a job after this long.
    pub poll_limit: Duration,
}

impl PixelLab {
    /// The real service, with the key from the environment or the config file.
    pub fn connect() -> Result<PixelLab> {
        Ok(PixelLab::with(Box::new(Http::new(API, crate::pixellab_key()?, "PixelLab"))))
    }

    pub fn with(t: Box<dyn Transport>) -> PixelLab {
        PixelLab { t, poll_every: Duration::from_secs(5), poll_limit: Duration::from_secs(30 * 60) }
    }

    /// Wait for background jobs; returns each job's final reply.
    fn wait(&self, jobs: &[String], what: &str, progress: &mut dyn Progress) -> Result<Vec<Value>> {
        let start = Instant::now();
        let mut done: Vec<Option<Value>> = vec![None; jobs.len()];
        loop {
            for (i, j) in jobs.iter().enumerate() {
                if done[i].is_some() {
                    continue;
                }
                let r: Value = serde_json::from_slice(&self.t.get(&format!("/background-jobs/{j}"))?).map_err(|e| Error::Failed(e.to_string()))?;
                match r["status"].as_str().unwrap_or("") {
                    "completed" => done[i] = Some(r),
                    "failed" => {
                        let why = r["last_response"]["detail"].as_str().or(r["last_response"]["error"].as_str()).unwrap_or("no reason given");
                        return Err(Error::Failed(format!("PixelLab couldn't make the {what}: {why}")));
                    }
                    _ => {}
                }
            }
            let n = done.iter().filter(|d| d.is_some()).count();
            if n == jobs.len() {
                return Ok(done.into_iter().flatten().collect());
            }
            if progress.cancelled() {
                return Err(Error::Cancelled);
            }
            if start.elapsed() > self.poll_limit {
                return Err(Error::Failed(format!("the {what} took longer than {} minutes; it may still finish on PixelLab's site", self.poll_limit.as_secs() / 60)));
            }
            let secs = start.elapsed().as_secs();
            progress.say(&if jobs.len() > 1 { format!("Making the {what}: {n} of {} done ({secs} s)", jobs.len()) } else { format!("Making the {what} ({secs} s)") });
            std::thread::sleep(self.poll_every);
        }
    }

    fn image_of(&self, v: &Value) -> Result<RgbaImage> {
        // Base64Image objects, bare base64 strings, or URLs.
        let b64 = v["base64"].as_str().or(v.as_str());
        match b64 {
            Some(s) if s.contains("://") => decode(&self.t.get(s)?),
            Some(s) => {
                let s = s.split_once("base64,").map_or(s, |(_, b)| b);
                let bytes = base64::engine::general_purpose::STANDARD.decode(s.trim()).map_err(|e| Error::Failed(format!("bad image data: {e}")))?;
                decode(&bytes)
            }
            None => Err(Error::Failed("PixelLab sent no image".into())),
        }
    }

    fn b64_png(img: &RgbaImage) -> Result<Value> {
        let bytes = pixelforge_render::Image { width: img.width, height: img.height, data: img.data.clone() }.png_bytes()?;
        Ok(json!({"type": "base64", "base64": base64::engine::general_purpose::STANDARD.encode(bytes), "format": "png"}))
    }

    /// Pro (a set of candidates) and Pro Flash (one image), optionally copying the look of `style`.
    fn better_image(&self, req: &Request, name: &str, palette: Option<&[Rgba]>, style: Option<&RgbaImage>, progress: &mut dyn Progress) -> Result<Generated> {
        let Request::Image { prompt, width, height, view, outline, detail, transparent, seed, quality, .. } = req else { unreachable!() };
        // These models take no view, outline or detail settings: say them in words, and leave the
        // look to the style picture when there is one.
        let mut description = format!("{prompt}, {view} view");
        if style.is_none() {
            description = format!("{description}, {outline}, {detail}");
        }
        let mut body = json!({"description": description, "image_size": {"width": width, "height": height}, "no_background": transparent});
        if let Some(st) = style {
            body["style_image"] = json!({"image": Self::b64_png(st)?, "size": {"width": st.width, "height": st.height}});
        } else if let Some(p) = palette {
            body["target_palette"] = json!({"colors": p.iter().map(|c| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])).collect::<Vec<_>>()});
        }
        if let Some(sd) = seed {
            body["seed"] = json!(sd);
        }
        let (path, what) = if *quality == Quality::Pro { ("/generate-image-v2", "candidates") } else { ("/create-image-pro-flash", "image") };
        progress.say(&format!("Making the {what}"));
        let r = self.t.post(path, &body)?;
        let job = r["background_job_id"].as_str().ok_or_else(|| Error::Failed("PixelLab started no job".into()))?.to_string();
        let done = self.wait(std::slice::from_ref(&job), what, progress)?;
        let lr = &done[0]["last_response"];
        let list: Vec<&Value> = match lr["images"].as_array() {
            Some(a) => a.iter().collect(),
            None => vec![&lr["image"]],
        };
        let imgs = list.into_iter().map(|v| self.image_of(v)).collect::<Result<Vec<_>>>()?;
        if imgs.is_empty() {
            return Err(Error::Failed("PixelLab sent no images".into()));
        }
        let sprites: Vec<Sprite> = imgs.iter().map(|i| convert::image_sprite(name, i, palette)).collect();
        let best = crate::best_candidate(&sprites, req);
        let sprite = sprites.into_iter().nth(best).expect("a candidate");
        let candidates = if imgs.len() > 1 { imgs } else { Vec::new() };
        let mut ids = json!({"job": job});
        if !candidates.is_empty() {
            ids["candidates"] = json!(candidates.len());
            ids["picked"] = json!(best);
        }
        Ok(Generated { sprite, ids, candidates })
    }

    fn image(&self, req: &Request, name: &str, palette: Option<&[Rgba]>, style: Option<&RgbaImage>, progress: &mut dyn Progress) -> Result<Generated> {
        let Request::Image { prompt, width, height, view, outline, detail, transparent, seed, role, quality, .. } = req else { unreachable!() };
        if !quality.is_standard() {
            return self.better_image(req, name, palette, style, progress);
        }
        // Buildings come out as isometric dioramas from the image model; PixelLab's map objects
        // draw them front-on, roof and front wall showing, standing on nothing.
        if role.as_deref() == Some("building") && *transparent && *width >= 32 && *height >= 32 {
            let mut body = json!({
                "description": prompt, "image_size": {"width": width, "height": height}, "view": view,
                "outline": if outline.contains("black") { "single color outline" } else { outline.as_str() },
                "detail": if detail == "highly detailed" { "high detail" } else { detail.as_str() },
            });
            if let Some(s) = seed {
                body["seed"] = json!(s);
            }
            progress.say("Making the building");
            let r = self.t.post("/map-objects", &body)?;
            let job = r["background_job_id"].as_str().ok_or_else(|| Error::Failed("PixelLab started no job".into()))?.to_string();
            let done = self.wait(std::slice::from_ref(&job), "building", progress)?;
            let img = self.image_of(&done[0]["last_response"]["image"])?;
            return Ok(Generated { sprite: convert::image_sprite(name, &img, palette), ids: json!({"object": r["object_id"], "job": job}), candidates: Vec::new() });
        }
        let mut body = json!({
            "description": prompt, "image_size": {"width": width, "height": height},
            "view": view, "outline": outline, "detail": detail, "no_background": transparent,
        });
        if let Some(s) = seed {
            body["seed"] = json!(s);
        }
        progress.say("Making the image");
        let r = self.t.post("/create-image-pixen", &body)?;
        let img = self.image_of(&r["image"])?;
        Ok(Generated { sprite: convert::image_sprite(name, &img, palette), ids: json!({}), candidates: Vec::new() })
    }

    fn animate(&self, req: &Request, name: &str, source: Option<&Sprite>, palette: Option<&[Rgba]>, progress: &mut dyn Progress) -> Result<Generated> {
        let Request::Animate { frame, pose, motion, tag, frames, seed, .. } = req else { unreachable!() };
        let s = source.ok_or_else(|| Error::Invalid("no sprite to animate".into()))?;
        let frame = &match pose {
            Some(p) => s.tags.iter().find(|t| &t.name == p).map(|t| t.start).ok_or_else(|| Error::Invalid(format!("{} has no animation called {p}", s.name)))?,
            None => *frame,
        };
        if *frame >= s.frame_count() {
            return Err(Error::Invalid(format!("{} has {} frames", s.name, s.frame_count())));
        }
        let img = pixelforge_render::composite(s, *frame, None);
        if img.width > 256 || img.height > 256 {
            return Err(Error::Invalid("PixelLab animates frames up to 256×256".into()));
        }
        let first = RgbaImage::from_raw(img.width, img.height, img.data)?;
        let mut body = json!({"first_frame": Self::b64_png(&first)?, "description": motion, "frame_count": frames});
        if let Some(sd) = seed {
            body["seed"] = json!(sd);
        }
        progress.say("Sending the frame");
        let r = self.t.post("/animate-pixminimax", &body)?;
        let job = r["background_job_id"].as_str().ok_or_else(|| Error::Failed("PixelLab started no job".into()))?.to_string();
        let done = self.wait(std::slice::from_ref(&job), "animation", progress)?;
        let lr = &done[0]["last_response"];
        let list = lr["images"].as_array().or(lr["frames"].as_array()).ok_or_else(|| Error::Failed("the animation came back with no frames".into()))?;
        let imgs = list.iter().map(|v| self.image_of(v)).collect::<Result<Vec<_>>>()?;
        // Use the source's own colours unless the project palette is set.
        let own: Vec<Rgba> = s.palette.clone();
        let pal = palette.or(Some(own.as_slice()));
        Ok(Generated { sprite: convert::frames_sprite(name, &imgs, Some(tag), 120, pal), ids: json!({"job": job}), candidates: Vec::new() })
    }

    fn tileset(&self, req: &Request, name: &str, source: Option<&Sprite>, palette: Option<&[Rgba]>, style: Option<&RgbaImage>, progress: &mut dyn Progress) -> Result<Generated> {
        let Request::Tileset { base, painted, terrain_name, tile, base_walkable, painted_walkable, into, seed, quality, side, .. } = req else { unreachable!() };
        if *side {
            return self.platforms(req, name, palette, style, progress);
        }
        let mut body = json!({
            "lower_description": painted, "upper_description": base,
            "tile_size": {"width": tile, "height": tile}, "transition_size": 0.0, "mode": "standard",
            "lower_walkable": painted_walkable, "upper_walkable": base_walkable,
        });
        if *quality == Quality::Pro {
            body["mode"] = json!("pro");
            // PixelLab takes the colours from the style picture or a palette, not both.
            match (style, palette) {
                (Some(st), _) => body["style_image"] = Self::b64_png(st)?,
                (None, Some(p)) => body["target_palette"] = json!({"colors": p.iter().map(|c| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])).collect::<Vec<_>>()}),
                _ => {}
            }
        }
        // Adding to an existing tileset: make the new one on the same base terrain.
        let adding = match (into, source) {
            (Some(_), Some(s)) => Some(s),
            (Some(t), None) => return Err(Error::Invalid(format!("couldn't read {t}"))),
            _ => None,
        };
        if let Some(src) = adding {
            let prov = pixelforge_core::generate::Provenance::of(src).ok_or_else(|| Error::Invalid(format!("{} wasn't made with PixelLab, so there's no base to build on", src.name)))?;
            let Request::Tileset { base: first_base, .. } = &prov.request else {
                return Err(Error::Invalid(format!("{} isn't a generated tileset", src.name)));
            };
            let base_id = match prov.ids["base_id"].as_str() {
                Some(b) => b.to_string(),
                None => {
                    let id = prov.ids["tileset"].as_str().ok_or_else(|| Error::Invalid(format!("{} has no PixelLab tileset id", src.name)))?;
                    let t: Value = serde_json::from_slice(&self.t.get(&format!("/tilesets/{id}"))?).map_err(|e| Error::Failed(e.to_string()))?;
                    t["metadata"]["terrain_ids"]["upper"].as_str().ok_or_else(|| Error::Failed(format!("PixelLab has no base terrain id for {}", src.name)))?.to_string()
                }
            };
            if base.trim().is_empty() {
                body["upper_description"] = json!(first_base);
            }
            // The reused base keeps the walkability its own tileset gave it.
            body.as_object_mut().expect("object").remove("upper_walkable");
            body["upper_base_tile_id"] = json!(base_id);
        }
        if let Some(s) = seed {
            body["seed"] = json!(s);
        }
        progress.say("Starting the tileset");
        let r = self.t.post("/create-tileset", &body)?;
        let id = r["tileset_id"].as_str().ok_or_else(|| Error::Failed("PixelLab returned no tileset id".into()))?.to_string();
        let job = r["background_job_id"].as_str().ok_or_else(|| Error::Failed("PixelLab started no job".into()))?.to_string();
        self.wait(std::slice::from_ref(&job), "tileset", progress)?;
        progress.say("Downloading the tiles");
        let t: Value = serde_json::from_slice(&self.t.get(&format!("/tilesets/{id}"))?).map_err(|e| Error::Failed(e.to_string()))?;
        let tiles = t["tileset"]["tiles"].as_array().or(t["tiles"].as_array()).ok_or_else(|| Error::Failed("the tileset came back with no tiles".into()))?;
        let mut wang = Vec::new();
        for tl in tiles {
            let c = &tl["corners"];
            let corners = ["NW", "NE", "SW", "SE"].map(|k| c[k].as_str() == Some("lower"));
            wang.push(WangTile { image: self.image_of(&tl["image"])?, corners });
        }
        let mut ids = json!({"tileset": id, "job": job});
        if let Some(b) = t["metadata"]["terrain_ids"]["upper"].as_str() {
            ids["base_id"] = json!(b);
        }
        let s = match adding {
            Some(src) => convert::add_wang_terrain(src, terrain_name, &wang, !painted_walkable, palette)?,
            None => convert::wang_tileset(name, terrain_name, &wang, !base_walkable, !painted_walkable, palette)?,
        };
        Ok(Generated { sprite: s, ids, candidates: Vec::new() })
    }

    /// Side-view platforms: PixelLab's sidescroller tileset, whose upper terrain is empty sky.
    fn platforms(&self, req: &Request, name: &str, palette: Option<&[Rgba]>, style: Option<&RgbaImage>, progress: &mut dyn Progress) -> Result<Generated> {
        let Request::Tileset { base: top, painted: body_desc, terrain_name, tile, seed, quality, .. } = req else { unreachable!() };
        let mut body = json!({
            "lower_description": body_desc,
            "transition_description": if top.trim().is_empty() { body_desc.as_str() } else { top.as_str() },
            "transition_size": if top.trim().is_empty() { 0.0 } else { 0.25 },
            "tile_size": {"width": tile, "height": tile},
            "mode": if *quality == Quality::Pro { "pro" } else { "standard" },
        });
        if let (Quality::Pro, Some(st)) = (quality, style) {
            body["style_image"] = Self::b64_png(st)?;
        }
        if let Some(s) = seed {
            body["seed"] = json!(s);
        }
        progress.say("Starting the platforms");
        let r = self.t.post("/create-tileset-sidescroller", &body)?;
        let id = r["tileset_id"].as_str().ok_or_else(|| Error::Failed("PixelLab returned no tileset id".into()))?.to_string();
        let job = r["background_job_id"].as_str().ok_or_else(|| Error::Failed("PixelLab started no job".into()))?.to_string();
        self.wait(std::slice::from_ref(&job), "platforms", progress)?;
        progress.say("Downloading the tiles");
        let t: Value = serde_json::from_slice(&self.t.get(&format!("/tilesets/{id}"))?).map_err(|e| Error::Failed(e.to_string()))?;
        let tiles = t["tileset"]["tiles"].as_array().or(t["tiles"].as_array()).ok_or_else(|| Error::Failed("the tileset came back with no tiles".into()))?;
        let mut wang = Vec::new();
        for tl in tiles {
            let c = &tl["corners"];
            wang.push(WangTile { image: self.image_of(&tl["image"])?, corners: ["NW", "NE", "SW", "SE"].map(|k| c[k].as_str() == Some("lower")) });
        }
        let mut ids = json!({"tileset": id, "job": job});
        if let Some(b) = t["metadata"]["terrain_ids"]["lower"].as_str() {
            ids["platform_id"] = json!(b);
        }
        // The sky can be crossed; the platforms are solid.
        let s = convert::wang_tileset(name, terrain_name, &wang, false, true, palette)?;
        Ok(Generated { sprite: s, ids, candidates: Vec::new() })
    }

    fn character(&self, req: &Request, name: &str, palette: Option<&[Rgba]>, progress: &mut dyn Progress) -> Result<Generated> {
        let Request::Character { prompt, size, view, outline, detail, directions, animations, frames, mirror_east, seed } = req else { unreachable!() };
        let mut body = json!({
            "description": prompt, "image_size": {"width": size, "height": size}, "view": view,
            "outline": outline, "detail": detail, "no_background": true,
        });
        if let Some(s) = seed {
            body["seed"] = json!(s);
        }
        progress.say("Starting the character");
        let r = self.t.post("/create-character-v3", &body)?;
        let cid = r["character_id"].as_str().ok_or_else(|| Error::Failed("PixelLab returned no character id".into()))?.to_string();
        let job = r["background_job_id"].as_str().ok_or_else(|| Error::Failed("PixelLab started no job".into()))?.to_string();
        self.wait(std::slice::from_ref(&job), "character", progress)?;
        let dirs = character_directions(*directions, *mirror_east);
        let mut groups: Vec<(String, Option<String>)> = Vec::new();
        for action in animations {
            let tag = animation_tag(action);
            progress.say(&format!("Starting the {tag} animation"));
            let mut body = json!({"character_id": cid, "mode": "pixminimax", "template_action": action, "animation_name": tag, "directions": dirs, "frame_count": frames});
            // All directions in one call; if the plan only allows one job at a time, one by one.
            let jobs = match self.t.post("/animate-character", &body) {
                Ok(r) => {
                    groups.push((tag.clone(), r["animation_group_id"].as_str().map(str::to_string)));
                    ids_of(&r)
                }
                Err(Error::Http { status: 403 | 429, .. }) => {
                    let mut group: Option<String> = None;
                    for d in &dirs {
                        body["directions"] = json!([d]);
                        if let Some(g) = &group {
                            body["animation_group_id"] = json!(g);
                        }
                        let r = self.t.post("/animate-character", &body)?;
                        group = group.or(r["animation_group_id"].as_str().map(str::to_string));
                        self.wait(&ids_of(&r), &format!("{tag} animation ({d})"), progress)?;
                    }
                    groups.push((tag.clone(), group));
                    vec![]
                }
                Err(e) => return Err(e),
            };
            self.wait(&jobs, &format!("{tag} animation"), progress)?;
        }
        progress.say("Downloading the frames");
        let c: Value = serde_json::from_slice(&self.t.get(&format!("/characters/{cid}"))?).map_err(|e| Error::Failed(e.to_string()))?;
        let mut rotations = BTreeMap::new();
        if let Some(m) = c["rotation_urls"].as_object() {
            for (d, url) in m {
                if let Some(u) = url.as_str() {
                    rotations.insert(d.clone(), self.image_of(&json!(u))?);
                }
            }
        }
        let mut clips: Vec<(String, Clips)> = Vec::new();
        for (tag, group) in &groups {
            let found = c["animations"].as_array().into_iter().flatten().find(|a| {
                group.as_deref().is_some_and(|g| a["animation_group_id"].as_str() == Some(g))
                    || a["display_name"].as_str() == Some(tag.as_str())
                    || a["animation_type"].as_str() == Some(tag.as_str())
            });
            let Some(a) = found else { continue };
            let mut per_dir = Clips::new();
            for d in a["directions"].as_array().into_iter().flatten() {
                let frames = d["frames"].as_array().into_iter().flatten().map(|f| self.image_of(f)).collect::<Result<Vec<_>>>()?;
                if let Some(dir) = d["direction"].as_str() {
                    per_dir.insert(dir.to_string(), frames);
                }
            }
            clips.push((tag.clone(), per_dir));
        }
        let s = convert::character_sprite(name, &rotations, &clips, *directions, palette)?;
        Ok(Generated { sprite: s, ids: json!({"character": cid}), candidates: Vec::new() })
    }
}

fn ids_of(r: &Value) -> Vec<String> {
    r["background_job_ids"].as_array().into_iter().flatten().filter_map(|j| j.as_str().map(str::to_string)).collect()
}

impl Provider for PixelLab {
    fn id(&self) -> &str {
        "pixellab"
    }

    fn balance(&self) -> Result<Balance> {
        let v: Value = serde_json::from_slice(&self.t.get("/balance")?).map_err(|e| Error::Failed(e.to_string()))?;
        Ok(Balance {
            generations: v["subscription"]["generations"].as_f64().unwrap_or(0.0),
            total: v["subscription"]["total"].as_f64().unwrap_or(0.0),
            plan: v["subscription"]["plan"].as_str().unwrap_or("").to_string(),
            usd: v["credits"]["usd"].as_f64().unwrap_or(0.0),
        })
    }

    fn generate(&self, req: &Request, name: &str, source: Option<&Sprite>, palette: Option<&[Rgba]>, style: Option<&RgbaImage>, progress: &mut dyn Progress) -> Result<Generated> {
        match req {
            Request::Image { .. } => self.image(req, name, palette, style, progress),
            Request::Character { .. } => self.character(req, name, palette, progress),
            Request::Tileset { .. } => self.tileset(req, name, source, palette, style, progress),
            Request::Animate { .. } => self.animate(req, name, source, palette, progress),
        }
    }
}
