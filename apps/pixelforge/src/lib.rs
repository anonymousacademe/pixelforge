//! pixelforge desktop app. For now a viewer: browse a workspace, look at sprites (with
//! animation playback) and maps (with levels), and see edits made elsewhere live.
//! The window lives in main.rs; this library is the app itself, so tests can drive it.

mod canvas;

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eframe::egui::{self, Color32, ColorImage, Key, RichText, TextureHandle, TextureOptions};
use pixelforge_core::workspace::{self, DocEntry, DocKind};
use pixelforge_core::{Orientation, Sprite, Tilemap};
use pixelforge_render::{Image, RenderOptions, composite, render_map};

enum Doc {
    Sprite { s: Sprite, frame: usize, playing: bool, elapsed: f64, shown: Vec<bool> },
    Map { m: Tilemap, ts: Sprite, top_level: usize, hide_roofs: bool },
}

struct Open {
    entry: DocEntry,
    doc: Doc,
    /// Files this view depends on (a map and its tileset) and when they last changed.
    watched: Vec<(PathBuf, Option<SystemTime>)>,
    texture: Option<TextureHandle>,
    dirty: bool,
}

pub struct App {
    dir: Option<PathBuf>,
    pub docs: Vec<DocEntry>,
    last_check: f64,
    open: Option<Open>,
    view: canvas::View,
    grid: bool,
    checker: TextureHandle,
    status: String,
}

fn modified(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

impl App {
    pub fn new(ctx: &egui::Context, dir: Option<PathBuf>) -> App {
        let (a, b) = (Color32::from_gray(204), Color32::from_gray(160));
        let checker = ctx.load_texture("checker", ColorImage::new([2, 2], vec![a, b, b, a]), TextureOptions::NEAREST_REPEAT);
        let mut app = App { dir: None, docs: vec![], last_check: 0.0, open: None, view: Default::default(), grid: true, checker, status: String::new() };
        if let Some(d) = dir {
            app.set_dir(d);
        }
        app
    }

    fn set_dir(&mut self, dir: PathBuf) {
        let dir = dir.canonicalize().unwrap_or(dir);
        self.docs = workspace::scan(&dir);
        self.status = format!("{} documents in {}", self.docs.len(), dir.display());
        self.dir = Some(dir);
        self.open = None;
    }

    pub fn open_doc(&mut self, entry: DocEntry, keep_view: bool) {
        let dir = self.dir.clone().unwrap();
        let prev = self.open.take();
        let result = match entry.kind {
            DocKind::Sprite => Sprite::load(&entry.path).map(|s| {
                // Keep the frame and layer toggles when the same sprite reloads.
                let (frame, playing, shown) = match prev.as_ref().map(|o| &o.doc) {
                    Some(Doc::Sprite { s: old, frame, playing, shown, .. }) if keep_view && old.layers.len() == s.layers.len() => {
                        ((*frame).min(s.frame_count() - 1), *playing, shown.clone())
                    }
                    _ => (0, false, s.layers.iter().map(|l| l.visible).collect()),
                };
                (Doc::Sprite { s, frame, playing, elapsed: 0.0, shown }, vec![entry.path.clone()])
            }),
            DocKind::Map => Tilemap::load(&entry.path).and_then(|m| {
                let ts_path = workspace::sprite_path(&dir, &m.tileset);
                let ts = Sprite::load(&ts_path)?;
                let (top_level, hide_roofs) = match prev.as_ref().map(|o| &o.doc) {
                    Some(Doc::Map { top_level, hide_roofs, .. }) if keep_view => ((*top_level).min(m.level_count() - 1), *hide_roofs),
                    _ => (m.level_count() - 1, false),
                };
                Ok((Doc::Map { m, ts, top_level, hide_roofs }, vec![entry.path.clone(), ts_path]))
            }),
        };
        match result {
            Ok((doc, files)) => {
                if !keep_view {
                    self.view = canvas::View::default();
                }
                let watched = files.into_iter().map(|p| (modified(&p), p)).map(|(t, p)| (p, t)).collect();
                self.open = Some(Open { entry, doc, watched, texture: prev.and_then(|o| o.texture), dirty: true });
            }
            Err(e) => self.status = format!("Couldn't open {}: {e}", entry.name),
        }
    }

    /// Pick up changes made by Claude, the Python tools or another editor.
    fn check_files(&mut self, now: f64) {
        if now - self.last_check < 0.5 {
            return;
        }
        self.last_check = now;
        let Some(dir) = self.dir.clone() else { return };
        let docs = workspace::scan(&dir);
        if docs.iter().map(|d| (&d.name, d.kind)).ne(self.docs.iter().map(|d| (&d.name, d.kind))) {
            self.docs = docs;
        }
        if let Some(o) = &self.open
            && o.watched.iter().any(|(p, t)| modified(p) != *t)
        {
            let entry = o.entry.clone();
            self.open_doc(entry, true);
            self.status = format!("Reloaded {} (changed on disk)", self.open.as_ref().map_or("", |o| o.entry.name.as_str()));
        }
    }

    fn render(o: &Open) -> Image {
        match &o.doc {
            Doc::Sprite { s, frame, shown, .. } => {
                let layers: Vec<usize> = shown.iter().enumerate().filter(|(_, v)| **v).map(|(i, _)| i).collect();
                composite(s, *frame, Some(&layers))
            }
            Doc::Map { m, ts, top_level, hide_roofs } => {
                render_map(m, ts, &RenderOptions { top_level: Some(*top_level), hide_roofs: *hide_roofs, ..Default::default() })
            }
        }
    }

    fn files_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.heading("pixelforge");
            if ui.button("Open folder…").clicked()
                && let Some(d) = rfd::FileDialog::new().pick_folder()
            {
                self.set_dir(d);
            }
        });
        if let Some(d) = &self.dir {
            ui.label(RichText::new(d.display().to_string()).small().weak());
        }
        ui.separator();
        let mut pick = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (kind, title) in [(DocKind::Sprite, "Sprites"), (DocKind::Map, "Maps")] {
                ui.label(RichText::new(title).strong());
                for d in self.docs.iter().filter(|d| d.kind == kind) {
                    let selected = self.open.as_ref().is_some_and(|o| o.entry.kind == kind && o.entry.name == d.name);
                    let label = if d.detail.is_empty() { d.name.clone() } else { format!("{}  ·  {}", d.name, d.detail) };
                    if ui.selectable_label(selected, label).clicked() {
                        pick = Some(d.clone());
                    }
                }
                ui.add_space(8.0);
            }
        });
        if let Some(d) = pick {
            self.open_doc(d, false);
        }
    }

    fn inspector(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        let Some(o) = &mut self.open else {
            ui.label("Nothing open");
            return;
        };
        let mut changed = false;
        match &mut o.doc {
            Doc::Sprite { s, frame, playing, shown, .. } => {
                ui.heading(&s.name);
                ui.label(format!("{} × {} px, {} colors", s.width, s.height, s.palette.len()));
                if let Some([tw, th]) = s.tile_size {
                    ui.label(format!("Tileset: {} tiles of {tw} × {th}", s.tile_count()));
                }
                ui.separator();
                let n = s.frame_count();
                if n > 1 {
                    ui.label(RichText::new("Animation").strong());
                    ui.horizontal(|ui| {
                        if ui.button(if *playing { "Pause" } else { "Play" }).clicked() {
                            *playing = !*playing;
                        }
                        ui.label(format!("{} ms", s.durations[*frame]));
                    });
                    changed |= ui.add(egui::Slider::new(frame, 0..=n - 1).text("frame")).changed();
                    for t in &s.tags {
                        if ui.small_button(format!("{}  ({}–{})", t.name, t.start, t.end)).clicked() {
                            *frame = t.start;
                            changed = true;
                        }
                    }
                    ui.separator();
                }
                ui.label(RichText::new("Layers").strong());
                for (i, l) in s.layers.iter().enumerate().rev() {
                    changed |= ui.checkbox(&mut shown[i], &l.name).changed();
                }
                ui.separator();
                ui.label(RichText::new("Palette").strong());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
                    for (i, c) in s.palette.iter().enumerate() {
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                        ui.painter().rect_filled(rect, 2.0, Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]));
                        resp.on_hover_text(format!("{}  {}", pixelforge_core::color::grid_char(i as u8 + 1), pixelforge_core::color::to_hex(*c)));
                    }
                });
            }
            Doc::Map { m, ts, top_level, hide_roofs } => {
                ui.heading(&m.name);
                ui.label(format!("{} × {} cells, tileset {}", m.cols, m.rows, ts.name));
                ui.label(format!("{:?}", m.orientation));
                ui.separator();
                if m.level_count() > 1 {
                    ui.label(RichText::new("Levels").strong());
                    ui.label(RichText::new("Levels above the one shown are hidden").small().weak());
                    for lv in (0..m.level_count()).rev() {
                        changed |= ui.radio_value(top_level, lv, format!("Level {lv}")).changed();
                    }
                    ui.separator();
                }
                if m.orientation == Orientation::Orthogonal && ts.terrains.iter().any(|t| t.kind == "roof" || t.name.starts_with("roof")) {
                    changed |= ui.checkbox(hide_roofs, "Hide roofs").changed();
                }
                ui.label(RichText::new("Layers").strong());
                for l in m.level_layers(*top_level).iter().rev() {
                    ui.label(format!("{}{}", l.name, if l.visible { "" } else { "  (hidden)" }));
                }
                if !m.markers.is_empty() {
                    ui.separator();
                    ui.label(format!("{} markers", m.markers.len()));
                }
            }
        }
        o.dirty |= changed;
        ui.separator();
        ui.checkbox(&mut self.grid, "Pixel grid (G)");
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let pressed = |k| ctx.input(|i| i.key_pressed(k));
        if pressed(Key::F) {
            self.view.fit = true;
        }
        if pressed(Key::Num1) {
            self.view.zoom = 1.0;
        }
        if pressed(Key::Plus) || pressed(Key::Equals) {
            self.view.step(true);
        }
        if pressed(Key::Minus) {
            self.view.step(false);
        }
        if pressed(Key::G) {
            self.grid = !self.grid;
        }
        let Some(o) = &mut self.open else { return };
        match &mut o.doc {
            Doc::Sprite { s, frame, playing, .. } => {
                let n = s.frame_count();
                if pressed(Key::Space) {
                    *playing = !*playing;
                }
                if pressed(Key::ArrowRight) {
                    *frame = (*frame + 1) % n;
                    o.dirty = true;
                }
                if pressed(Key::ArrowLeft) {
                    *frame = (*frame + n - 1) % n;
                    o.dirty = true;
                }
            }
            Doc::Map { m, top_level, .. } => {
                if pressed(Key::PageUp) && *top_level + 1 < m.level_count() {
                    *top_level += 1;
                    o.dirty = true;
                }
                if pressed(Key::PageDown) && *top_level > 0 {
                    *top_level -= 1;
                    o.dirty = true;
                }
            }
        }
    }

    fn animate(&mut self, ctx: &egui::Context) {
        let Some(o) = &mut self.open else { return };
        if let Doc::Sprite { s, frame, playing: true, elapsed, .. } = &mut o.doc {
            *elapsed += ctx.input(|i| i.stable_dt) as f64 * 1000.0;
            let due = s.durations[*frame] as f64;
            if *elapsed >= due {
                *elapsed -= due;
                *frame = (*frame + 1) % s.frame_count();
                o.dirty = true;
            }
            ctx.request_repaint();
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        self.check_files(now);
        self.shortcuts(&ctx);
        self.animate(&ctx);
        ctx.request_repaint_after(std::time::Duration::from_millis(500));

        let mut hover_text = String::new();
        egui::Panel::left("files").default_size(230.0).show(ui, |ui| self.files_panel(ui));
        egui::Panel::right("inspector").default_size(240.0).show(ui, |ui| self.inspector(ui));
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(&self.status);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(format!("{}%", (self.view.zoom * 100.0) as u32));
                    ui.label(RichText::new(&hover_text).monospace());
                });
            });
        });
        egui::CentralPanel::no_frame().show(ui, |ui| {
            if self.dir.is_none() {
                ui.centered_and_justified(|ui| ui.label("Open a pixelforge folder (the one with your sprite .json files) to begin."));
                return;
            }
            let Some(o) = &mut self.open else {
                ui.centered_and_justified(|ui| ui.label("Pick a sprite or map on the left."));
                return;
            };
            if o.dirty || o.texture.is_none() {
                let img = Self::render(o);
                let color = ColorImage::from_rgba_unmultiplied([img.width, img.height], &img.data);
                match &mut o.texture {
                    Some(t) => t.set(color, TextureOptions::NEAREST),
                    None => o.texture = Some(ctx.load_texture("doc", color, TextureOptions::NEAREST)),
                }
                o.dirty = false;
            }
            let tile_grid = match &o.doc {
                Doc::Sprite { s, .. } => s.tile_size,
                Doc::Map { m, ts, .. } if m.orientation == Orientation::Orthogonal => ts.tile_size,
                Doc::Map { .. } => None,
            };
            let overlay = canvas::Overlay { grid: self.grid && matches!(o.doc, Doc::Sprite { .. }), tile_grid };
            let hover = canvas::show(ui, &mut self.view, o.texture.as_ref().unwrap(), &self.checker, &overlay);
            if let Some((x, y)) = hover.pixel {
                hover_text = match &o.doc {
                    Doc::Sprite { s, frame, .. } => {
                        let layer = (0..s.layers.len()).rev().find(|&l| s.cels[l][*frame].pixels[y * s.width + x] != 0);
                        let idx = layer.map_or(0, |l| s.cels[l][*frame].pixels[y * s.width + x]);
                        format!("{x}, {y}   {}", if idx == 0 { "transparent".into() } else { pixelforge_core::color::to_hex(s.color(idx)) })
                    }
                    Doc::Map { m, ts, .. } if m.orientation == Orientation::Orthogonal => {
                        let [tw, th] = ts.tile_size.unwrap_or([1, 1]);
                        format!("cell {}, {}", x / tw, y / th)
                    }
                    Doc::Map { .. } => format!("{x}, {y} px"),
                };
            }
        });
    }
}
