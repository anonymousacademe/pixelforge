//! The Generate dialog: make images, characters, tilesets and animations with PixelLab, on a
//! background thread, into the open workspace. Shows the balance and the estimated cost, asks
//! first above the workspace's limit, and opens the result when it's done.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::Arc;

use eframe::egui::{self, Color32, RichText};
use pixelforge_core::generate::style::Style;
use pixelforge_core::generate::{CHARACTER_ANIMATIONS, DETAILS, OUTLINES, Quality, Request, Settings, VIEWS};
use pixelforge_gen::{Balance, PixelLab, Progress, Provider, Report};

/// Makes the provider (the real PixelLab, or a fake in tests). Called on the worker thread.
pub type ProviderFactory = Arc<dyn Fn() -> pixelforge_gen::Result<Box<dyn Provider + Send>> + Send + Sync>;

pub fn pixellab() -> ProviderFactory {
    Arc::new(|| Ok(Box::new(PixelLab::connect()?) as Box<dyn Provider + Send>))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Image,
    Character,
    Tileset,
    Animate,
}

enum Msg {
    Balance(Result<Balance, String>),
    Progress(String),
    Done(Result<Report, String>),
}

struct Worker {
    tx: Sender<Msg>,
    cancel: Arc<AtomicBool>,
}

impl Progress for Worker {
    fn say(&mut self, m: &str) {
        let _ = self.tx.send(Msg::Progress(m.to_string()));
    }
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// What the dialog asks the app to do.
pub enum Outcome {
    Close,
    /// A sprite was saved: rescan and open it.
    Made { name: String, message: String },
}

pub struct Generate {
    pub mode: Mode,
    pub prompt: String,
    pub width: u32,
    pub height: u32,
    pub view: String,
    pub outline: String,
    pub detail: String,
    pub transparent: bool,
    /// What kind of image (prop, building, item, creature; "" for none): the style adds its words.
    pub role: String,
    pub char_size: u32,
    pub directions: u8,
    pub animations: Vec<bool>,
    pub frames: u32,
    pub mirror_east: bool,
    pub base: String,
    pub painted: String,
    pub terrain_name: String,
    pub tile: u32,
    pub painted_walkable: bool,
    pub base_solid: bool,
    /// Add the terrain to this existing tileset ("" makes a new one).
    pub into: String,
    /// Standard, or one of PixelLab's better models (images and tilesets).
    pub quality: Quality,
    /// Workspace assets to copy the look of, comma-separated (better models only).
    pub style_from: String,
    pub sprite: String,
    pub motion: String,
    pub tag: String,
    pub anim_frames: u32,
    pub source_frame: usize,
    pub seed: String,
    pub name: String,
    /// The user typed a name: stop suggesting one.
    pub name_set: bool,
    pub settings: Settings,
    /// The workspace style: its words are added to descriptions and its palette locks results.
    pub style: Option<Style>,
    pub balance: Option<Result<Balance, String>>,
    /// Waiting for "yes, spend it".
    pub confirm: bool,
    pub progress: Option<String>,
    pub error: Option<String>,
    rx: Option<Receiver<Msg>>,
    tx: Sender<Msg>,
    cancel: Arc<AtomicBool>,
    pub running: bool,
    factory: ProviderFactory,
    started: f64,
}

impl Generate {
    pub fn new(dir: &Path, factory: ProviderFactory) -> Generate {
        let (tx, rx) = channel();
        let style = Style::load(dir).ok().flatten();
        let st = style.clone().unwrap_or_default();
        let g = Generate {
            mode: Mode::Image,
            prompt: String::new(),
            width: st.image,
            height: st.image,
            view: st.view.clone(),
            outline: st.outline.clone(),
            detail: st.detail.clone(),
            transparent: true,
            role: String::new(),
            char_size: st.character,
            directions: 4,
            animations: CHARACTER_ANIMATIONS.iter().map(|(a, _)| *a == "walking" || *a == "idle breathing").collect(),
            frames: 8,
            mirror_east: true,
            base: String::new(),
            painted: String::new(),
            terrain_name: String::new(),
            tile: st.tile,
            painted_walkable: false,
            base_solid: false,
            into: String::new(),
            quality: Quality::Standard,
            style_from: String::new(),
            sprite: String::new(),
            motion: String::new(),
            tag: "idle".into(),
            anim_frames: 8,
            source_frame: 0,
            seed: String::new(),
            name: String::new(),
            name_set: false,
            settings: Settings::load(dir),
            style,
            balance: None,
            confirm: false,
            progress: None,
            error: None,
            rx: Some(rx),
            tx: tx.clone(),
            cancel: Arc::new(AtomicBool::new(false)),
            running: false,
            factory: factory.clone(),
            started: 0.0,
        };
        // The balance, without blocking the window.
        std::thread::spawn(move || {
            let b = factory().and_then(|p| p.balance()).map_err(|e| e.to_string());
            let _ = tx.send(Msg::Balance(b));
        });
        g
    }

    /// Fill the form from an earlier request (Regenerate / make a variation).
    pub fn load(&mut self, r: &Request) {
        match r.clone() {
            Request::Image { prompt, width, height, view, outline, detail, transparent, role, quality, style_from, .. } => {
                (self.mode, self.prompt, self.width, self.height, self.view, self.outline, self.detail, self.transparent) = (Mode::Image, prompt, width, height, view, outline, detail, transparent);
                self.role = role.unwrap_or_default();
                (self.quality, self.style_from) = (quality, style_from.join(", "));
            }
            Request::Character { prompt, size, view, outline, detail, directions, animations, frames, mirror_east, .. } => {
                (self.mode, self.prompt, self.char_size, self.view, self.outline, self.detail, self.directions, self.frames, self.mirror_east) = (Mode::Character, prompt, size, view, outline, detail, directions, frames, mirror_east);
                self.animations = CHARACTER_ANIMATIONS.iter().map(|(a, _)| animations.iter().any(|x| x == a)).collect();
            }
            Request::Tileset { base, painted, terrain_name, tile, base_walkable, painted_walkable, into, quality, style_from, .. } => {
                (self.mode, self.base, self.painted, self.terrain_name, self.tile, self.base_solid, self.painted_walkable) = (Mode::Tileset, base, painted, terrain_name, tile, !base_walkable, painted_walkable);
                self.into = into.unwrap_or_default();
                (self.quality, self.style_from) = (quality, style_from.join(", "));
            }
            Request::Animate { sprite, frame, motion, tag, frames, .. } => {
                (self.mode, self.sprite, self.source_frame, self.motion, self.tag, self.anim_frames) = (Mode::Animate, sprite, frame, motion, tag, frames);
            }
        }
    }

    /// The style references typed in, in order.
    fn style_list(&self) -> Vec<String> {
        if self.quality.is_standard() {
            return Vec::new();
        }
        self.style_from.split(',').map(str::trim).filter(|n| !n.is_empty()).map(str::to_string).collect()
    }

    pub fn request(&self) -> Request {
        let seed = self.seed.trim().parse().ok();
        match self.mode {
            Mode::Image => Request::Image {
                prompt: self.prompt.trim().into(),
                width: self.width,
                height: self.height,
                view: self.view.clone(),
                outline: self.outline.clone(),
                detail: self.detail.clone(),
                transparent: self.transparent,
                role: (!self.role.is_empty()).then(|| self.role.clone()),
                quality: self.quality,
                style_from: self.style_list(),
                seed,
            },
            Mode::Character => Request::Character {
                prompt: self.prompt.trim().into(),
                size: self.char_size,
                view: self.view.clone(),
                outline: self.outline.clone(),
                detail: self.detail.clone(),
                directions: self.directions,
                animations: CHARACTER_ANIMATIONS.iter().zip(&self.animations).filter(|(_, on)| **on).map(|((a, _), _)| a.to_string()).collect(),
                frames: self.frames,
                mirror_east: self.mirror_east,
                seed,
            },
            Mode::Tileset => Request::Tileset {
                base: self.base.trim().into(),
                painted: self.painted.trim().into(),
                terrain_name: self.terrain_name.trim().into(),
                tile: self.tile,
                base_walkable: !self.base_solid,
                painted_walkable: self.painted_walkable,
                into: (!self.into.is_empty()).then(|| self.into.clone()),
                side: false,
                quality: if self.quality == Quality::Flash { Quality::Pro } else { self.quality },
                style_from: self.style_list(),
                seed,
            },
            Mode::Animate => Request::Animate {
                sprite: self.sprite.clone(),
                frame: self.source_frame,
                pose: None,
                motion: self.motion.trim().into(),
                tag: self.tag.trim().into(),
                frames: self.anim_frames,
                seed,
            },
        }
    }

    fn start(&mut self, dir: &Path, now: f64) {
        let req = self.request();
        let name = self.name.trim().to_string();
        let (dir, tx, factory) = (dir.to_path_buf(), self.tx.clone(), self.factory.clone());
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        self.running = true;
        self.confirm = false;
        self.error = None;
        self.progress = Some("Starting".into());
        self.started = now;
        std::thread::spawn(move || {
            let mut w = Worker { tx: tx.clone(), cancel };
            let r = factory().and_then(|p| pixelforge_gen::run(p.as_ref(), &dir, &name, &req, &mut w)).map_err(|e| e.to_string());
            let _ = tx.send(Msg::Done(r));
        });
    }

    /// Take messages from the worker threads; returns a finished run.
    fn poll(&mut self) -> Option<Result<Report, String>> {
        let rx = self.rx.as_ref()?;
        let mut done = None;
        while let Ok(m) = rx.try_recv() {
            match m {
                Msg::Balance(b) => self.balance = Some(b),
                Msg::Progress(p) => self.progress = Some(p),
                Msg::Done(r) => {
                    self.running = false;
                    self.progress = None;
                    if let Ok(rep) = &r
                        && let (Some(Ok(b)), Some(left)) = (&mut self.balance, rep.left)
                    {
                        b.generations = left;
                    }
                    done = Some(r);
                }
            }
        }
        done
    }
}

fn combo(ui: &mut egui::Ui, id: &str, value: &mut String, options: &[&str]) {
    egui::ComboBox::from_id_salt(id).selected_text(value.as_str()).width(190.0).show_ui(ui, |ui| {
        for o in options {
            ui.selectable_value(value, o.to_string(), *o);
        }
    });
}

fn num_combo<T: PartialEq + Copy + std::fmt::Display>(ui: &mut egui::Ui, id: &str, value: &mut T, options: &[T]) {
    egui::ComboBox::from_id_salt(id).selected_text(value.to_string()).width(70.0).show_ui(ui, |ui| {
        for o in options {
            ui.selectable_value(value, *o, o.to_string());
        }
    });
}

/// Draw the dialog. `sprites` lists the workspace's sprites (for Animate).
/// Model quality, and which assets to copy the look of.
fn quality_rows(ui: &mut egui::Ui, g: &mut Generate, sprites: &[String], tilesets: &[String]) {
    ui.label("Quality");
    let options: &[(Quality, &str, &str)] = if g.mode == Mode::Image {
        &[
            (Quality::Standard, "standard", "PixelLab's quick model: about 1 generation"),
            (Quality::Flash, "flash: one better image", "PixelLab Pro Flash: 5–9 generations for one image"),
            (Quality::Pro, "pro: a set to pick from", "PixelLab Pro: 10–25 generations for a set of candidates (64 at 32 px); pick one in the Assets view"),
        ]
    } else {
        &[(Quality::Standard, "standard", "About 1 generation"), (Quality::Pro, "pro", "PixelLab's pro tileset: 15 generations, better texture and edges")]
    };
    if g.mode == Mode::Tileset && g.quality == Quality::Flash {
        g.quality = Quality::Pro;
    }
    let current = options.iter().find(|o| o.0 == g.quality).map_or("standard", |o| o.1);
    egui::ComboBox::from_id_salt("gen-quality").selected_text(current).width(190.0).show_ui(ui, |ui| {
        for (q, label, tip) in options {
            ui.selectable_value(&mut g.quality, *q, *label).on_hover_text(*tip);
        }
    });
    ui.end_row();
    if !g.quality.is_standard() {
        ui.label("Copy the look of");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut g.style_from).desired_width(190.0).hint_text("chest, hero"))
                .on_hover_text("Assets already in the workspace whose colours, shading and outline the result copies (comma-separated). Flash uses the first one that fits its canvas.");
            egui::ComboBox::from_id_salt("gen-style-add").selected_text("add").width(60.0).show_ui(ui, |ui| {
                for n in sprites.iter().chain(tilesets) {
                    if ui.selectable_label(false, n).clicked() {
                        if !g.style_from.trim().is_empty() {
                            g.style_from.push_str(", ");
                        }
                        g.style_from.push_str(n);
                    }
                }
            });
        });
        ui.end_row();
    }
}

pub fn show(ctx: &egui::Context, g: &mut Generate, dir: &Path, sprites: &[String], tilesets: &[String]) -> Option<Outcome> {
    let now = ctx.input(|i| i.time);
    let mut out = None;
    if let Some(r) = g.poll() {
        match r {
            Ok(rep) => {
                let used = rep.used.map_or("?".to_string(), |u| format!("{u}"));
                let left = rep.left.map_or(String::new(), |l| format!(", {} left", l.floor()));
                let checks = if rep.checks.is_empty() { String::new() } else { format!(". Check it: {}", rep.checks.join("; ")) };
                out = Some(Outcome::Made { name: rep.name.clone(), message: format!("Generated {} ({used} generations used{left}){checks}", rep.path.display()) });
            }
            Err(e) => g.error = Some(e),
        }
    }
    if g.running || g.balance.is_none() {
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    }
    let mut open = true;
    egui::Window::new("Generate with PixelLab").id(egui::Id::unique("generate")).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).open(&mut open).default_width(460.0).collapsible(false).show(ctx, |ui| {
        ui.add_enabled_ui(!g.running, |ui| {
            ui.horizontal(|ui| {
                for (m, label, tip) in [
                    (Mode::Image, "Image", "One still: a prop, item or creature"),
                    (Mode::Character, "Character", "Faces 4 or 8 ways, with walk/idle and other animations"),
                    (Mode::Tileset, "Tileset", "A map tileset: a base fill and one auto-tiling terrain"),
                    (Mode::Animate, "Animate", "Animate a frame of one of your sprites"),
                ] {
                    if ui.selectable_label(g.mode == m, label).on_hover_text(tip).clicked() && g.mode != m {
                        g.mode = m;
                        g.confirm = false;
                    }
                }
            });
            ui.separator();
            egui::Grid::new("gen-form").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                match g.mode {
                    Mode::Image | Mode::Character => {
                        ui.label("Describe it");
                        ui.add(egui::TextEdit::multiline(&mut g.prompt).desired_rows(2).desired_width(300.0).hint_text(if g.mode == Mode::Image { "small wooden chest with iron bands" } else { "young knight in silver armour, red cape" }));
                        ui.end_row();
                        if g.mode == Mode::Image {
                            ui.label("Kind");
                            let before = g.role.clone();
                            egui::ComboBox::from_id_salt("gen-role").selected_text(if g.role.is_empty() { "any image" } else { g.role.as_str() }).width(190.0).show_ui(ui, |ui| {
                                ui.selectable_value(&mut g.role, String::new(), "any image");
                                for r in pixelforge_core::generate::style::ROLES {
                                    ui.selectable_value(&mut g.role, r.to_string(), r);
                                }
                            })
                            .response
                            .on_hover_text("A prop, building, item or creature: sized against a character and described so it comes out on its own, with no ground or background");
                            if g.role != before {
                                let st = g.style.clone().unwrap_or_default();
                                if let Some(r) = st.role(&g.role) {
                                    (g.width, g.height) = st.size_for((r.scale, r.scale));
                                    g.view = if r.view.is_empty() { st.view.clone() } else { r.view };
                                }
                            }
                            ui.end_row();
                            ui.label("Size (px)");
                            ui.horizontal(|ui| {
                                ui.add(egui::DragValue::new(&mut g.width).range(16..=512).speed(4));
                                ui.label("×");
                                ui.add(egui::DragValue::new(&mut g.height).range(16..=512).speed(4));
                                ui.checkbox(&mut g.transparent, "Transparent");
                            });
                        } else {
                            ui.label("Frame size (px)");
                            ui.horizontal(|ui| {
                                num_combo(ui, "gen-size", &mut g.char_size, &[32, 48, 64, 96, 128]);
                                ui.label("Directions");
                                num_combo(ui, "gen-dirs", &mut g.directions, &[4, 8]);
                            });
                            ui.end_row();
                            ui.label("Animations");
                            ui.horizontal_wrapped(|ui| {
                                for (i, (a, _)) in CHARACTER_ANIMATIONS.iter().enumerate() {
                                    ui.checkbox(&mut g.animations[i], *a);
                                }
                            });
                            ui.end_row();
                            ui.label("Frames each");
                            ui.horizontal(|ui| {
                                num_combo(ui, "gen-frames", &mut g.frames, &[4, 8, 12, 16]);
                                ui.checkbox(&mut g.mirror_east, "Mirror east from west").on_hover_text("Saves a generation per animation: the right-facing clips are the left ones flipped");
                            });
                        }
                        ui.end_row();
                        ui.label("View");
                        combo(ui, "gen-view", &mut g.view, &VIEWS);
                        ui.end_row();
                        ui.label("Outline");
                        combo(ui, "gen-outline", &mut g.outline, &OUTLINES);
                        ui.end_row();
                        ui.label("Detail");
                        combo(ui, "gen-detail", &mut g.detail, &DETAILS);
                        ui.end_row();
                    }
                    Mode::Tileset => {
                        ui.label("Tileset");
                        egui::ComboBox::from_id_salt("gen-into").selected_text(if g.into.is_empty() { "a new tileset" } else { g.into.as_str() }).width(190.0).show_ui(ui, |ui| {
                            ui.selectable_value(&mut g.into, String::new(), "a new tileset");
                            for t in tilesets {
                                ui.selectable_value(&mut g.into, t.clone(), format!("add to {t}"));
                            }
                        });
                        ui.end_row();
                        if g.into.is_empty() {
                            ui.label("Base terrain");
                            ui.add(egui::TextEdit::singleline(&mut g.base).desired_width(300.0).hint_text("short green meadow grass"));
                            ui.end_row();
                        }
                        ui.label("Painted terrain");
                        ui.add(egui::TextEdit::singleline(&mut g.painted).desired_width(300.0).hint_text("clear blue pond water"));
                        ui.end_row();
                        ui.label("Its name");
                        ui.add(egui::TextEdit::singleline(&mut g.terrain_name).desired_width(140.0).hint_text("water"));
                        ui.end_row();
                        if g.into.is_empty() {
                            ui.label("Tile size");
                            num_combo(ui, "gen-tile", &mut g.tile, &[16, 24, 32]);
                            ui.end_row();
                        }
                        ui.label("Walking");
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut g.painted_walkable, "Painted terrain is walkable");
                            if g.into.is_empty() {
                                ui.checkbox(&mut g.base_solid, "Base blocks");
                            }
                        });
                        ui.end_row();
                    }
                    Mode::Animate => {
                        ui.label("Sprite");
                        egui::ComboBox::from_id_salt("gen-sprite").selected_text(if g.sprite.is_empty() { "pick one" } else { g.sprite.as_str() }).width(190.0).show_ui(ui, |ui| {
                            for s in sprites {
                                ui.selectable_value(&mut g.sprite, s.clone(), s);
                            }
                        });
                        ui.end_row();
                        ui.label("Frame");
                        ui.add(egui::DragValue::new(&mut g.source_frame).range(0..=999));
                        ui.end_row();
                        ui.label("Motion");
                        ui.add(egui::TextEdit::singleline(&mut g.motion).desired_width(300.0).hint_text("bouncing gently, squash and stretch"));
                        ui.end_row();
                        ui.label("Animation name");
                        ui.add(egui::TextEdit::singleline(&mut g.tag).desired_width(140.0));
                        ui.end_row();
                        ui.label("Frames");
                        num_combo(ui, "gen-aframes", &mut g.anim_frames, &[4, 8, 12, 16, 24, 32, 40]);
                        ui.end_row();
                    }
                }
                if matches!(g.mode, Mode::Image | Mode::Tileset) {
                    quality_rows(ui, g, sprites, tilesets);
                }
                ui.label("Seed");
                ui.add(egui::TextEdit::singleline(&mut g.seed).desired_width(100.0).hint_text("random"));
                ui.end_row();
                let req = g.request();
                let adding = g.mode == Mode::Tileset && !g.into.is_empty();
                if adding {
                    g.name = g.into.clone();
                } else if !g.name_set {
                    g.name = pixelforge_gen::suggest_name(dir, &req);
                }
                ui.label("Save as");
                if ui.add_enabled(!adding, egui::TextEdit::singleline(&mut g.name).desired_width(200.0)).changed() {
                    g.name_set = true;
                }
                ui.end_row();
            });
        });
        if let Some(st) = &g.style {
            let words = if st.description.is_empty() { String::new() } else { format!(", adds \"{}\"", st.description) };
            let pal = if st.palette.is_empty() { String::new() } else { format!(", {} colours", st.palette.len()) };
            ui.label(RichText::new(format!("Style: {}{words}{pal}", if st.name.is_empty() { "this workspace" } else { &st.name })).small().weak())
                .on_hover_text("From .pixelforge/style.json: its words are added to every description and results are locked to its palette");
        }
        ui.separator();
        match &g.balance {
            None => {
                ui.label(RichText::new("Checking your PixelLab balance…").weak());
            }
            Some(Ok(b)) => {
                ui.label(format!("{}: {} of {} generations left", if b.plan.is_empty() { "PixelLab" } else { &b.plan }, b.generations.floor(), b.total));
            }
            Some(Err(e)) => {
                ui.label(RichText::new(e).color(Color32::from_rgb(255, 150, 110)));
            }
        }
        let req = g.request();
        let est = req.estimate();
        let problem = req.validate().err().map(|e| e.to_string()).or_else(|| pixelforge_core::assets::check_name(g.name.trim()).err().map(|e| e.to_string())).or_else(|| {
            (g.into.is_empty() || g.mode != Mode::Tileset).then_some(()).and_then(|_| pixelforge_core::workspace::sprite_path(dir, g.name.trim()).exists().then(|| format!("{} already exists", g.name.trim())))
        });
        if let Some(p) = &problem {
            ui.label(RichText::new(p).small().weak());
        }
        if g.running {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(g.progress.clone().unwrap_or_default());
            });
            ui.label(RichText::new(format!("{:.0} s. Characters take a few minutes; you can keep working.", now - g.started)).small().weak());
            if ui.button("Stop waiting").on_hover_text("Stops this window waiting. PixelLab may still finish (and charge for) jobs already started.").clicked() {
                g.cancel.store(true, Ordering::Relaxed);
            }
        } else if g.confirm {
            ui.label(RichText::new(format!("This uses about {est} generations, more than your limit of {}. Go ahead?", g.settings.confirm_over)).color(Color32::from_rgb(255, 214, 120)));
            ui.horizontal(|ui| {
                if ui.button(format!("Spend about {est}")).clicked() {
                    g.start(dir, now);
                }
                if ui.button("Cancel").clicked() {
                    g.confirm = false;
                }
            });
        } else {
            let label = format!("Generate (about {est} generation{})", if est == 1.0 { "" } else { "s" });
            let ok = problem.is_none() && matches!(g.balance, Some(Ok(_)));
            if ui.add_enabled(ok, egui::Button::new(label)).clicked() {
                if g.settings.needs_confirm(est) {
                    g.confirm = true;
                } else {
                    g.start(dir, now);
                }
            }
        }
        if let Some(e) = &g.error {
            ui.label(RichText::new(format!("Failed: {e}")).color(Color32::from_rgb(255, 120, 100)));
        }
        egui::CollapsingHeader::new("Settings").show(ui, |ui| {
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.label("Ask first above");
                changed |= ui.add(egui::DragValue::new(&mut g.settings.confirm_over).range(0.0..=1000.0)).changed();
                ui.label("generations");
            });
            changed |= ui.checkbox(&mut g.settings.use_project_palette, "Lock results to the project palette (if there is one)").changed();
            if changed {
                let _ = g.settings.save(dir);
            }
            let month = pixelforge_core::generate::now().saturating_sub(30 * 86_400);
            ui.label(RichText::new(format!("Used in this workspace in the last 30 days: {}", pixelforge_core::generate::spent_since(dir, month))).small().weak());
        });
    });
    if !open && !g.running {
        out = out.or(Some(Outcome::Close));
    }
    out
}

/// The workspace's sprite names, for the Animate picker.
pub fn sprite_names(docs: &[pixelforge_core::workspace::DocEntry]) -> Vec<String> {
    docs.iter().filter(|d| d.kind == pixelforge_core::workspace::DocKind::Sprite && d.detail.is_empty()).map(|d| d.name.clone()).collect()
}

/// The workspace's tileset names, for adding a terrain to one.
pub fn tileset_names(docs: &[pixelforge_core::workspace::DocEntry]) -> Vec<String> {
    docs.iter().filter(|d| d.kind == pixelforge_core::workspace::DocKind::Sprite && d.detail == "tileset").map(|d| d.name.clone()).collect()
}
