//! pixelforge desktop app: browse a workspace, draw and animate sprites, edit maps (with
//! levels and markers), and see edits made elsewhere live. The window lives in main.rs; this library is
//! the app itself, so tests can drive it.

pub mod assets_view;
mod canvas;
pub mod editor;
pub mod generator;
mod gameprops;
pub mod importer;
pub mod mapeditor;

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eframe::egui::{self, Color32, ColorImage, Key, Modifiers, RichText, TextureHandle, TextureOptions};
use editor::{Editor, Tool};
use mapeditor::{MapEditor, MapTool};
use pixelforge_core::color::{grid_char, to_hex};
use importer::{Import, Outcome};
use pixelforge_core::pixelize::{Ramp, Recipe, presets};
use pixelforge_core::workspace::{self, DocEntry, DocKind};
use pixelforge_core::{Orientation, Rgba, Sprite, Tilemap};
use pixelforge_render::{Image, RenderOptions, composite, render_map};

pub enum Doc {
    Sprite { s: Sprite, frame: usize, playing: bool, elapsed: f64, shown: Vec<bool>, ed: Box<Editor> },
    Map { m: Tilemap, ts: Sprite, top_level: usize, hide_roofs: bool, cutaway: bool, shadows: bool, lighting: bool, ed: Box<MapEditor> },
}

pub struct Open {
    pub entry: DocEntry,
    pub doc: Doc,
    /// Files this view depends on (a map and its tileset) and when they last changed.
    watched: Vec<(PathBuf, Option<SystemTime>)>,
    texture: Option<TextureHandle>,
    dirty: bool,
}

impl Open {
    pub fn unsaved(&self) -> bool {
        match &self.doc {
            Doc::Sprite { ed, .. } => ed.unsaved,
            Doc::Map { ed, .. } => ed.unsaved,
        }
    }

    fn rewatch(&mut self) {
        for (p, t) in &mut self.watched {
            *t = modified(p);
        }
    }
}

/// Something the user asked for that would throw away unsaved edits.
#[derive(Clone)]
enum Pending {
    Open(DocEntry),
    Folder(PathBuf),
    Revert,
    Quit,
}

pub struct App {
    dir: Option<PathBuf>,
    pub docs: Vec<DocEntry>,
    last_check: f64,
    pub open: Option<Open>,
    view: canvas::View,
    grid: bool,
    checker: TextureHandle,
    pub status: String,
    pending: Option<Pending>,
    quitting: bool,
    title: String,
    /// Where "Export game" writes (asked the first time).
    pub export_dir: Option<PathBuf>,
    /// The import / re-run pixelize dialog, while open.
    pub import: Option<Box<Import>>,
    pub project: Project,
    /// New ramp name in the inspector.
    ramp_name: String,
    /// The Assets view (shown instead of the canvas while `show_assets`).
    pub assets: assets_view::AssetsView,
    pub show_assets: bool,
    /// The Generate dialog, while open.
    pub generate: Option<Box<generator::Generate>>,
    /// Makes the AI provider (PixelLab; a fake in tests).
    pub gen_factory: generator::ProviderFactory,
}

/// The project palette and ramps (`.pixelforge/project.json`), reloaded when the file changes.
#[derive(Default)]
pub struct Project {
    pub palette: Option<Vec<Rgba>>,
    pub ramps: Vec<Ramp>,
    /// Only project colours can be added to sprites (in the editor's color picker).
    pub lock: bool,
    modified: Option<SystemTime>,
}

impl Project {
    fn load(dir: &Path) -> Project {
        Project {
            palette: presets::project_palette(dir).ok().flatten(),
            ramps: presets::project_ramps(dir).unwrap_or_default(),
            lock: false,
            modified: modified(&pixelforge_core::palette::project_path(dir)),
        }
    }
}

fn modified(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

fn color32([r, g, b, a]: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

impl App {
    pub fn new(ctx: &egui::Context, dir: Option<PathBuf>) -> App {
        let (a, b) = (Color32::from_gray(204), Color32::from_gray(160));
        let checker = ctx.load_texture("checker", ColorImage::new([2, 2], vec![a, b, b, a]), TextureOptions::NEAREST_REPEAT);
        let mut app = App {
            dir: None,
            docs: vec![],
            last_check: 0.0,
            open: None,
            view: Default::default(),
            grid: true,
            checker,
            status: String::new(),
            pending: None,
            quitting: false,
            title: String::new(),
            export_dir: None,
            import: None,
            project: Project::default(),
            ramp_name: String::new(),
            assets: Default::default(),
            show_assets: false,
            generate: None,
            gen_factory: generator::pixellab(),
        };
        if let Some(d) = dir {
            app.set_dir(d);
        }
        app
    }

    fn unsaved(&self) -> bool {
        self.open.as_ref().is_some_and(Open::unsaved)
    }

    /// Do `p` now, or ask first if it would lose unsaved edits.
    fn request(&mut self, p: Pending) {
        if self.unsaved() {
            self.pending = Some(p);
        } else {
            self.perform(p);
        }
    }

    fn perform(&mut self, p: Pending) {
        match p {
            Pending::Open(e) => self.open_doc(e, false),
            Pending::Folder(d) => self.set_dir(d),
            Pending::Revert => {
                if let Some(e) = self.open.as_ref().map(|o| o.entry.clone()) {
                    self.open = None;
                    self.open_doc(e, false);
                    self.status = "Reverted to the saved file".into();
                }
            }
            Pending::Quit => self.quitting = true,
        }
    }

    fn set_dir(&mut self, dir: PathBuf) {
        let dir = dir.canonicalize().unwrap_or(dir);
        self.docs = workspace::scan(&dir);
        self.status = format!("{} documents in {}", self.docs.len(), dir.display());
        self.project = Project::load(&dir);
        self.dir = Some(dir);
        self.open = None;
        self.import = None;
        self.assets = Default::default();
    }

    /// Open the Generate dialog, optionally filled in from an earlier request or set to animate a sprite.
    pub fn open_generate(&mut self, request: Option<&pixelforge_core::generate::Request>, animate: Option<String>) {
        let Some(dir) = self.dir.clone() else { return };
        if self.generate.as_ref().is_some_and(|g| g.running) {
            self.status = "A generation is still running".into();
            return;
        }
        let mut g = Box::new(generator::Generate::new(&dir, self.gen_factory.clone()));
        if let Some(r) = request {
            g.load(r);
        }
        if let Some(s) = animate {
            g.mode = generator::Mode::Animate;
            g.sprite = s;
        } else if request.is_none()
            && let Some(o) = &self.open
            && o.entry.kind == DocKind::Sprite
        {
            g.sprite = o.entry.name.clone();
        }
        self.generate = Some(g);
    }

    fn generate_dialog(&mut self, ctx: &egui::Context) {
        let (Some(dir), Some(g)) = (self.dir.clone(), &mut self.generate) else { return };
        let (names, tilesets) = (generator::sprite_names(&self.docs), generator::tileset_names(&self.docs));
        match generator::show(ctx, g, &dir, &names, &tilesets) {
            None => {}
            Some(generator::Outcome::Close) => self.generate = None,
            Some(generator::Outcome::Made { name, message }) => {
                self.generate = None;
                self.docs = workspace::scan(&dir);
                self.status = message;
                if let Some(e) = self.docs.iter().find(|d| d.kind == DocKind::Sprite && d.name == name).cloned() {
                    self.show_assets = false;
                    self.request(Pending::Open(e));
                }
            }
        }
    }

    /// Carry out what the Assets view asked for.
    pub fn assets_action(&mut self, a: assets_view::Action) {
        match a {
            assets_view::Action::Open(e) => {
                self.show_assets = false;
                if self.open.as_ref().is_none_or(|o| o.entry.path != e.path) {
                    self.request(Pending::Open(e));
                }
            }
            assets_view::Action::Status(s) => self.status = s,
            assets_view::Action::Generate { request, animate } => self.open_generate(request.as_ref(), animate),
            assets_view::Action::Changed { gone, message } => {
                if let Some(dir) = &self.dir {
                    self.docs = workspace::scan(dir);
                }
                if self.open.as_ref().is_some_and(|o| o.entry.path == gone) {
                    self.open = None;
                }
                self.status = message;
            }
        }
    }

    /// Open the pixelize dialog on an image file (PNG, JPEG or WebP).
    pub fn start_import(&mut self, path: &Path) {
        let Some(dir) = self.dir.clone() else {
            self.status = "Open a folder first: the sprite is made there".into();
            return;
        };
        match Import::open(path, &dir) {
            Ok(i) => self.import = Some(Box::new(i)),
            Err(e) => self.status = e,
        }
    }

    /// Open the pixelize dialog with the open sprite's stored settings.
    pub fn rerun_import(&mut self) {
        let (Some(dir), Some(Open { doc: Doc::Sprite { s, .. }, .. })) = (self.dir.clone(), &self.open) else { return };
        match Import::rerun(s, &dir) {
            Ok(i) => self.import = Some(Box::new(i)),
            Err(e) => self.status = e,
        }
    }

    fn import_dialog(&mut self, ctx: &egui::Context) {
        let (Some(dir), Some(imp)) = (self.dir.clone(), &mut self.import) else { return };
        let Some(outcome) = importer::show(ctx, imp, &dir, &self.docs, &self.checker) else { return };
        let name = imp.name.clone();
        self.import = None;
        match outcome {
            Outcome::Cancel => {}
            Outcome::Create(sprite) => {
                let path = workspace::sprite_path(&dir, &name);
                match sprite.save(&path) {
                    Ok(()) => {
                        self.docs = workspace::scan(&dir);
                        if let Some(e) = self.docs.iter().find(|d| d.kind == DocKind::Sprite && d.name == name).cloned() {
                            self.request(Pending::Open(e));
                        }
                        self.status = format!("Made {} ({} × {}, {} colors)", path.display(), sprite.width, sprite.height, sprite.palette.len());
                    }
                    Err(e) => self.status = format!("Couldn't save {}: {e}", path.display()),
                }
            }
            Outcome::Replace(sprite) => {
                if let Some(o) = &mut self.open
                    && let Doc::Sprite { s, frame, shown, ed, .. } = &mut o.doc
                {
                    ed.checkpoint(s);
                    let keep = s.name.clone();
                    *s = *sprite;
                    s.name = keep;
                    *frame = (*frame).min(s.frame_count() - 1);
                    *shown = s.layers.iter().map(|l| l.visible).collect();
                    ed.clamp(s);
                    o.dirty = true;
                    self.status = "Re-pixelized (Undo puts the old version back; Save keeps it)".into();
                }
            }
        }
    }

    pub fn open_doc(&mut self, entry: DocEntry, keep_view: bool) {
        let Some(dir) = self.dir.clone() else { return };
        let prev = self.open.take();
        let result = match entry.kind {
            DocKind::Sprite => Sprite::load(&entry.path).map(|s| {
                // Keep the frame, layer toggles and tool when the same sprite reloads.
                let mut ed = Box::new(Editor::new(&s));
                let (frame, playing, shown) = match prev.map(|o| o.doc) {
                    Some(Doc::Sprite { s: old, frame, playing, shown, ed: old_ed, .. }) if keep_view && old.layers.len() == s.layers.len() => {
                        ed.keep_tools(&old_ed, &s);
                        (frame.min(s.frame_count() - 1), playing, shown)
                    }
                    _ => (0, false, s.layers.iter().map(|l| l.visible).collect()),
                };
                (Doc::Sprite { s, frame, playing, elapsed: 0.0, shown, ed }, vec![entry.path.clone()])
            }),
            DocKind::Map => Tilemap::load(&entry.path).and_then(|m| {
                let ts_path = workspace::sprite_path(&dir, &m.tileset);
                let ts = Sprite::load(&ts_path)?;
                let mut ed = Box::new(MapEditor::new(&ts));
                let (top_level, hide_roofs, cutaway, shadows, lighting) = match prev.map(|o| o.doc) {
                    Some(Doc::Map { top_level, hide_roofs, cutaway, shadows, lighting, ed: old, .. }) if keep_view => {
                        ed.keep_tools(&old, &ts);
                        (top_level.min(m.level_count() - 1), hide_roofs, cutaway, shadows, lighting)
                    }
                    _ => (m.level_count() - 1, false, false, false, false),
                };
                Ok((Doc::Map { m, ts, top_level, hide_roofs, cutaway, shadows, lighting, ed }, vec![entry.path.clone(), ts_path]))
            }),
        };
        match result {
            Ok((doc, files)) => {
                if !keep_view {
                    self.view = canvas::View::default();
                }
                let watched = files.into_iter().map(|p| (modified(&p), p)).map(|(t, p)| (p, t)).collect();
                self.open = Some(Open { entry, doc, watched, texture: None, dirty: true });
            }
            Err(e) => self.status = format!("Couldn't open {}: {e}", entry.name),
        }
    }

    pub fn save(&mut self) {
        let Some(o) = &mut self.open else { return };
        let saved = match &mut o.doc {
            Doc::Sprite { s, ed, .. } => s.save(&o.entry.path).map(|()| ed.unsaved = false),
            Doc::Map { m, ed, .. } => m.save(&o.entry.path).map(|()| ed.unsaved = false),
        };
        match saved {
            Ok(()) => {
                self.status = format!("Saved {}", o.entry.path.display());
                o.rewatch();
            }
            Err(e) => self.status = format!("Couldn't save {}: {e}", o.entry.name),
        }
    }

    /// Export the workspace's saved files for the game.
    pub fn export_game(&mut self) {
        let (Some(dir), Some(out)) = (self.dir.clone(), self.export_dir.clone()) else { return };
        let unsaved = if self.unsaved() { " (unsaved edits not included: save first)" } else { "" };
        self.status = match pixelforge_render::export::export_workspace(&dir, &out) {
            Ok(r) => {
                let head = format!("Exported {} maps, {} sprites to {}{unsaved}", r.maps, r.sprites, out.display());
                match r.warnings.first() {
                    None => head,
                    Some(w) => format!("{head}. {} warning(s); first: {w}", r.warnings.len()),
                }
            }
            Err(e) => format!("Export failed: {e}"),
        };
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
        if modified(&pixelforge_core::palette::project_path(&dir)) != self.project.modified {
            let lock = self.project.lock;
            self.project = Project::load(&dir);
            self.project.lock = lock && self.project.palette.is_some();
        }
        let Some(o) = &mut self.open else { return };
        if !o.watched.iter().any(|(p, t)| modified(p) != *t) {
            return;
        }
        if o.unsaved() {
            // Don't throw away edits made here; say so once.
            o.rewatch();
            self.status = format!("{} changed on disk. You have unsaved edits: Save keeps yours, Revert loads the file.", o.entry.name);
            return;
        }
        let entry = o.entry.clone();
        self.open_doc(entry, true);
        self.status = format!("Reloaded {} (changed on disk)", self.open.as_ref().map_or("", |o| o.entry.name.as_str()));
    }

    fn render(o: &Open) -> Image {
        match &o.doc {
            Doc::Sprite { s, frame, shown, .. } => {
                let layers: Vec<usize> = shown.iter().enumerate().filter(|(_, v)| **v).map(|(i, _)| i).collect();
                composite(s, *frame, Some(&layers))
            }
            Doc::Map { m, ts, top_level, hide_roofs, cutaway, shadows, lighting, .. } => {
                let opts = RenderOptions {
                    top_level: Some(*top_level),
                    hide_roofs: *hide_roofs,
                    cutaway: *cutaway,
                    shadows: *shadows,
                    lighting: *lighting,
                    ..Default::default()
                };
                render_map(m, ts, &opts)
            }
        }
    }

    fn refresh(o: &mut Open, tex: &TextureHandle) {
        if let Doc::Sprite { s, frame, shown, .. } = &mut o.doc {
            // Undo can bring back a sprite with other layers or frames.
            shown.resize(s.layers.len(), true);
            *frame = (*frame).min(s.frame_count() - 1);
        }
        let img = Self::render(o);
        let mut tex = tex.clone();
        tex.set(ColorImage::from_rgba_unmultiplied([img.width, img.height], &img.data), TextureOptions::NEAREST);
        o.dirty = false;
    }

    fn files_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.heading("pixelforge");
            if ui.button("Open folder…").clicked()
                && let Some(d) = rfd::FileDialog::new().pick_folder()
            {
                self.request(Pending::Folder(d));
            }
        });
        if self.dir.is_some() {
            ui.toggle_value(&mut self.show_assets, "Assets").on_hover_text("Browse, tag and manage every sprite, tileset and map");
        }
        if self.dir.is_some()
            && ui.button("Import image…").on_hover_text("Pixelize a PNG, JPEG or WebP into a new sprite (or drop the file on the window)").clicked()
            && let Some(p) = rfd::FileDialog::new().add_filter("Images", &["png", "jpg", "jpeg", "webp"]).pick_file()
        {
            self.start_import(&p);
        }
        if self.dir.is_some() && ui.button("Generate…").on_hover_text("Make images, characters, tilesets and animations with PixelLab").clicked() {
            self.open_generate(None, None);
        }
        if let Some(d) = &self.dir {
            ui.label(RichText::new(d.display().to_string()).small().weak());
            ui.horizontal(|ui| {
                let tip = match &self.export_dir {
                    Some(e) => format!("Write game.json, maps, tilesets and sprite sheets to {}", e.display()),
                    None => "Write game.json, maps, tilesets and sprite sheets for the game (asks for a folder)".into(),
                };
                if ui.button("Export game").on_hover_text(tip).clicked() {
                    if self.export_dir.is_none() {
                        self.export_dir = rfd::FileDialog::new().set_title("Export the game to").pick_folder();
                    }
                    self.export_game();
                }
                if self.export_dir.is_some()
                    && ui.small_button("Change folder").clicked()
                    && let Some(e) = rfd::FileDialog::new().set_title("Export the game to").pick_folder()
                {
                    self.export_dir = Some(e);
                }
            });
        }
        ui.separator();
        let mut pick = None;
        let unsaved = self.unsaved();
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (kind, title) in [(DocKind::Sprite, "Sprites"), (DocKind::Map, "Maps")] {
                ui.label(RichText::new(title).strong());
                for d in self.docs.iter().filter(|d| d.kind == kind) {
                    let selected = self.open.as_ref().is_some_and(|o| o.entry.kind == kind && o.entry.name == d.name);
                    let mut label = if d.detail.is_empty() { d.name.clone() } else { format!("{}  ·  {}", d.name, d.detail) };
                    if selected && unsaved {
                        label.push_str("  *");
                    }
                    let r = ui.selectable_label(selected, label);
                    if r.clicked() && (!selected || self.show_assets) {
                        pick = Some(d.clone());
                    }
                }
                ui.add_space(8.0);
            }
        });
        if let Some(d) = pick {
            self.show_assets = false;
            if self.open.as_ref().is_none_or(|o| o.entry.path != d.path) {
                self.request(Pending::Open(d));
            }
        }
    }

    fn inspector(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        if self.show_assets
            && let Some(dir) = self.dir.clone()
        {
            let busy = self.open.as_ref().filter(|o| o.unsaved()).map(|o| o.entry.path.clone());
            let act = egui::ScrollArea::vertical().show(ui, |ui| self.assets.details(ui, &dir, &self.checker, busy.as_deref())).inner;
            if let Some(a) = act {
                self.assets_action(a);
            }
            return;
        }
        let mut action = None;
        let mut save = false;
        let Some(o) = &mut self.open else {
            ui.label("Nothing open");
            return;
        };
        let mut changed = false;
        let mut rerun = false;
        let mut project_action = None;
        let grid = &mut self.grid;
        let doc_tex = o.texture.clone();
        let project = &mut self.project;
        let ramp_name = &mut self.ramp_name;
        egui::ScrollArea::vertical().show(ui, |ui| {
            match &mut o.doc {
                Doc::Sprite { s, frame, playing, shown, ed, .. } => {
                    ui.heading(&s.name);
                    ui.label(format!("{} × {} px, {} colors", s.width, s.height, s.palette.len()));
                    if let Some([tw, th]) = s.tile_size {
                        ui.label(format!("Tileset: {} tiles of {tw} × {th}", s.tile_count()));
                    }
                    ui.horizontal(|ui| {
                        if ui.add_enabled(ed.unsaved, egui::Button::new("Save")).on_hover_text("Ctrl+S").clicked() {
                            save = true;
                        }
                        if ui.add_enabled(ed.can_undo(), egui::Button::new("Undo")).on_hover_text("Ctrl+Z").clicked() {
                            changed |= ed.undo(s);
                        }
                        if ui.add_enabled(ed.can_redo(), egui::Button::new("Redo")).on_hover_text("Ctrl+Shift+Z").clicked() {
                            changed |= ed.redo(s);
                        }
                        if ed.unsaved && ui.button("Revert").clicked() {
                            action = Some(Pending::Revert);
                        }
                    });
                    if let Some(r) = Recipe::of(s) {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(format!("Pixelized from {}", r.source)).small().weak());
                            if ui.small_button("Re-run pixelize…").on_hover_text("Same settings; change them, then Apply (undoable)").clicked() {
                                rerun = true;
                            }
                        });
                    }
                    ui.separator();
                    changed |= sprite_tools(ui, s, frame, playing, shown, ed, project);
                    if s.tile_size.is_some() {
                        ui.separator();
                        changed |= gameprops::tileset_props(ui, s, ed, doc_tex.as_ref());
                    }
                    ui.separator();
                    project_action = project_tools(ui, s, ed, project, ramp_name, &mut changed);
                }
                Doc::Map { m, ts, top_level, hide_roofs, cutaway, shadows, lighting, ed } => {
                    ui.heading(&m.name);
                    ui.label(format!("{} × {} cells, {:?}, tileset {}", m.cols, m.rows, m.orientation, ts.name));
                    ui.horizontal(|ui| {
                        if ui.add_enabled(ed.unsaved, egui::Button::new("Save")).on_hover_text("Ctrl+S").clicked() {
                            save = true;
                        }
                        if ui.add_enabled(ed.can_undo(), egui::Button::new("Undo")).on_hover_text("Ctrl+Z").clicked() {
                            changed |= ed.undo(m);
                        }
                        if ui.add_enabled(ed.can_redo(), egui::Button::new("Redo")).on_hover_text("Ctrl+Shift+Z").clicked() {
                            changed |= ed.redo(m);
                        }
                        if ed.unsaved && ui.button("Revert").clicked() {
                            action = Some(Pending::Revert);
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        if m.orientation == Orientation::Orthogonal && ts.terrains.iter().any(pixelforge_core::autotile::is_roof) {
                            changed |= ui.checkbox(hide_roofs, "Hide roofs").changed();
                        }
                        if m.orientation == Orientation::Isometric && !ts.wall_sets.is_empty() {
                            changed |= ui.checkbox(cutaway, "Cutaway").on_hover_text("Lower walls in front of rooms").changed();
                        }
                        if m.orientation == Orientation::Isometric {
                            changed |= ui.checkbox(shadows, "Shadows").changed();
                            changed |= ui.checkbox(lighting, "Lighting").on_hover_text("Dark rooms, light markers").changed();
                        }
                    });
                    ui.separator();
                    changed |= mapeditor::map_tools(ui, m, ts, top_level, ed);
                    *top_level = (*top_level).min(m.level_count() - 1);
                }
            }
            ui.separator();
            ui.checkbox(grid, "Grid (Ctrl+G)");
        });
        o.dirty |= changed;
        if save {
            self.save();
        }
        if rerun {
            self.rerun_import();
        }
        if let Some(a) = project_action
            && let Some(dir) = self.dir.clone()
        {
            let done = match &a {
                ProjectAction::SetPalette(c) => presets::set_project_palette(&dir, c),
                ProjectAction::AddRamp(r) => presets::set_project_ramp(&dir, r),
            };
            match done {
                Ok(()) => {
                    let lock = self.project.lock;
                    self.project = Project::load(&dir);
                    self.project.lock = lock && self.project.palette.is_some();
                    self.status = match a {
                        ProjectAction::SetPalette(c) => format!("Project palette set ({} colors)", c.len()),
                        ProjectAction::AddRamp(r) => format!("Ramp \"{}\" saved to the project", r.name),
                    };
                }
                Err(e) => self.status = format!("Couldn't update the project: {e}"),
            }
        }
        if let Some(p) = action {
            self.request(p);
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let cmd = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        if cmd(Modifiers::COMMAND, Key::S) {
            self.save();
        }
        if cmd(Modifiers::COMMAND, Key::G) {
            self.grid = !self.grid;
        }
        let plain = |k: Key| ctx.input(|i| i.key_pressed(k) && !i.modifiers.command && !i.modifiers.alt);
        if plain(Key::F) {
            self.view.fit = true;
        }
        if plain(Key::Num1) {
            self.view.zoom = 1.0;
        }
        if plain(Key::Plus) || plain(Key::Equals) {
            self.view.step(true);
        }
        if plain(Key::Minus) {
            self.view.step(false);
        }
        let Some(o) = &mut self.open else { return };
        match &mut o.doc {
            Doc::Sprite { s, frame, playing, ed, .. } => {
                if cmd(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || cmd(Modifiers::COMMAND, Key::Y) {
                    o.dirty |= ed.redo(s);
                }
                if cmd(Modifiers::COMMAND, Key::Z) {
                    o.dirty |= ed.undo(s);
                }
                let n = s.frame_count();
                *frame = (*frame).min(n - 1);
                for t in Tool::ALL {
                    if plain(Key::from_name(t.key()).expect("tool keys are letters")) {
                        ed.tool = t;
                    }
                }
                if plain(Key::X) {
                    std::mem::swap(&mut ed.primary, &mut ed.secondary);
                }
                if plain(Key::Enter) {
                    *playing = !*playing;
                }
                if plain(Key::ArrowRight) || plain(Key::Period) {
                    *frame = (*frame + 1) % n;
                    o.dirty = true;
                }
                if plain(Key::ArrowLeft) || plain(Key::Comma) {
                    *frame = (*frame + n - 1) % n;
                    o.dirty = true;
                }
            }
            Doc::Map { m, top_level, ed, .. } => {
                if cmd(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || cmd(Modifiers::COMMAND, Key::Y) {
                    o.dirty |= ed.redo(m);
                }
                if cmd(Modifiers::COMMAND, Key::Z) {
                    o.dirty |= ed.undo(m);
                }
                for t in MapTool::ALL {
                    if plain(Key::from_name(t.key()).expect("tool keys are letters")) {
                        ed.tool = t;
                    }
                }
                if (plain(Key::Delete) || plain(Key::Backspace))
                    && let Some(i) = ed.selected
                {
                    ed.delete_marker(m, i);
                    o.dirty = true;
                }
                *top_level = (*top_level).min(m.level_count() - 1);
                if plain(Key::PageUp) && *top_level + 1 < m.level_count() {
                    *top_level += 1;
                    o.dirty = true;
                }
                if plain(Key::PageDown) && *top_level > 0 {
                    *top_level -= 1;
                    o.dirty = true;
                }
            }
        }
    }

    fn animate(&mut self, ctx: &egui::Context) {
        let Some(o) = &mut self.open else { return };
        if let Doc::Sprite { s, frame, playing: true, elapsed, ed, .. } = &mut o.doc {
            if ed.stroking() {
                return;
            }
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

    /// Mouse painting on the canvas. Returns a warning for the status bar, if any.
    fn paint(o: &mut Open, ctx: &egui::Context, hover: &canvas::Hover) -> Option<String> {
        if let Doc::Map { .. } = o.doc {
            return Self::paint_map(o, ctx, hover);
        }
        let Doc::Sprite { s, frame, shown, ed, playing, .. } = &mut o.doc else { return None };
        let (pressed, down, alt) = ctx.input(|i| {
            let p = &i.pointer;
            let pressed = [p.button_pressed(egui::PointerButton::Primary), p.button_pressed(egui::PointerButton::Secondary)];
            (pressed, p.primary_down() || p.secondary_down(), i.modifiers.alt)
        });
        let mut warn = None;
        if ed.stroking() {
            if down {
                if let Some(p) = hover.point {
                    o.dirty |= ed.drag(s, *frame, shown, p);
                }
            } else {
                ed.end(s);
            }
        } else if hover.over
            && !hover.panning
            && let Some(p) = hover.point
            && let Some(secondary) = [false, true].into_iter().find(|&b| pressed[usize::from(b)])
        {
            *playing = false;
            let tool = if alt { Tool::Picker } else { ed.tool };
            if tool != Tool::Picker && !shown[ed.layer] {
                warn = Some(format!("Layer \"{}\" is hidden; show it to see what you draw", s.layers[ed.layer].name));
            }
            o.dirty |= ed.begin(s, *frame, shown, tool, p, secondary);
        }
        warn
    }

    /// Mouse editing on a map: cells under the pointer on the level shown.
    fn paint_map(o: &mut Open, ctx: &egui::Context, hover: &canvas::Hover) -> Option<String> {
        let Doc::Map { m, ts, top_level, hide_roofs, ed, .. } = &mut o.doc else { return None };
        let level = *top_level;
        let (pressed, down, alt) = ctx.input(|i| {
            let p = &i.pointer;
            let pressed = [p.button_pressed(egui::PointerButton::Primary), p.button_pressed(egui::PointerButton::Secondary)];
            (pressed, p.primary_down() || p.secondary_down(), i.modifiers.alt)
        });
        let grid = hover.point.map(|(x, y)| pixelforge_core::markers::grid_at(m, ts, x as f64 + 0.5, y as f64 + 0.5, level));
        let cell = grid.map(|(gx, gy)| (gx.floor() as i64, gy.floor() as i64));
        ed.hover = cell.filter(|_| hover.over && !hover.panning);
        let result = if ed.stroking() {
            match cell {
                Some(c) if down => ed.drag(m, ts, level, c),
                _ if down => Ok(false),
                _ => ed.end(m, ts, level, grid),
            }
        } else if hover.over
            && !hover.panning
            && let Some(c) = cell
            && let Some(secondary) = [false, true].into_iter().find(|&b| pressed[usize::from(b)])
        {
            if *hide_roofs && !secondary && ed.tool != MapTool::Erase && ed.paints_roof(ts) {
                *hide_roofs = false; // painting a roof you can't see
            }
            ed.begin(m, ts, level, c, secondary, alt)
        } else {
            Ok(false)
        };
        match result {
            Ok(changed) => {
                if changed {
                    o.dirty = true;
                    ctx.request_repaint(); // so the inspector shows the change next frame
                }
                None
            }
            Err(e) => Some(format!("Couldn't edit the map: {e}")),
        }
    }

    fn unsaved_dialog(&mut self, ctx: &egui::Context) {
        let Some(p) = self.pending.clone() else { return };
        let name = self.open.as_ref().map_or(String::new(), |o| o.entry.name.clone());
        let revert = matches!(p, Pending::Revert);
        let mut choice = None;
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("unsaved")).show(ctx, |ui| {
            ui.heading("Unsaved changes");
            ui.label(if revert { format!("Throw away your edits to {name} and load the saved file?") } else { format!("Save your edits to {name} first?") });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if !revert && ui.button("Save").clicked() {
                    choice = Some(true);
                }
                if ui.button(if revert { "Revert" } else { "Don't save" }).clicked() {
                    choice = Some(false);
                }
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    cancel = true;
                }
            });
        });
        if cancel {
            self.pending = None;
        }
        if let Some(save) = choice {
            self.pending = None;
            if save {
                self.save();
                if self.unsaved() {
                    return; // the save failed; the status bar says why
                }
            } else if let Some(o) = &mut self.open {
                match &mut o.doc {
                    Doc::Sprite { ed, .. } => ed.unsaved = false,
                    Doc::Map { ed, .. } => ed.unsaved = false,
                }
            }
            self.perform(p);
        }
    }

    fn window_title(&mut self, ctx: &egui::Context) {
        let title = match &self.open {
            Some(o) => format!("{}{} - pixelforge", o.entry.name, if o.unsaved() { " *" } else { "" }),
            None => "pixelforge".into(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }
}

/// The sprite inspector: tools, colors, layers, frames. Returns whether the image changed.
fn sprite_tools(ui: &mut egui::Ui, s: &mut Sprite, frame: &mut usize, playing: &mut bool, shown: &mut Vec<bool>, ed: &mut Editor, project: &Project) -> bool {
    let locked = project.palette.as_deref().filter(|_| project.lock);
    let mut changed = false;
    ui.label(RichText::new("Tools").strong());
    ui.horizontal_wrapped(|ui| {
        for t in Tool::ALL {
            ui.selectable_value(&mut ed.tool, t, t.label()).on_hover_text(format!("{} ({})", t.label(), t.key()));
        }
    });
    match ed.tool {
        Tool::Rect | Tool::Ellipse => {
            ui.checkbox(&mut ed.filled, "Filled");
        }
        Tool::Fill => {
            ui.checkbox(&mut ed.contiguous, "Only connected pixels");
        }
        _ => {}
    }
    ui.label(RichText::new("Left button draws the 1st color, right button the 2nd. Alt+click picks a color. Space+drag or middle-drag pans.").small().weak());
    ui.separator();

    ui.label(RichText::new("Colors").strong());
    ui.horizontal(|ui| {
        for (label, idx) in [("1st", ed.primary), ("2nd", ed.secondary)] {
            ui.label(label);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(28.0, 20.0), egui::Sense::hover());
            swatch(ui, rect, s, idx);
        }
        if ui.small_button("Swap").on_hover_text("X").clicked() {
            std::mem::swap(&mut ed.primary, &mut ed.secondary);
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
        for i in 0..=s.palette.len() as u8 {
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::click());
            swatch(ui, rect, s, i);
            for (sel, color) in [(ed.secondary, Color32::from_rgb(255, 170, 0)), (ed.primary, Color32::WHITE)] {
                if sel == i {
                    ui.painter().rect_stroke(rect, 2.0, egui::Stroke::new(2.0, color), egui::StrokeKind::Inside);
                }
            }
            if resp.clicked() {
                ed.primary = i;
            }
            if resp.secondary_clicked() {
                ed.secondary = i;
            }
            let what = if i == 0 { "transparent".to_string() } else { to_hex(s.color(i)) };
            resp.on_hover_text(format!("{}  {what}", if i == 0 { '.' } else { grid_char(i) }));
        }
    });
    if let Some(pal) = locked {
        ui.label(RichText::new("Palette locked to the project: add colors from it below.").small().weak());
        if ed.primary > 0 && !pal.contains(&s.color(ed.primary)) {
            ui.label(RichText::new("The 1st color isn't in the project palette (Snap fixes all).").small().color(Color32::from_rgb(230, 160, 60)));
        }
    }
    ui.add_enabled_ui(locked.is_none(), |ui| ui.horizontal(|ui| {
        if ed.primary > 0 {
            let mut c = color32(s.color(ed.primary));
            ui.label("Edit 1st:");
            if egui::color_picker::color_edit_button_srgba(ui, &mut c, egui::color_picker::Alpha::OnlyBlend).changed() {
                ed.set_color(s, ed.primary, c.to_srgba_unmultiplied());
                changed = true;
            }
        }
        if ui.add_enabled(s.palette.len() < pixelforge_core::color::MAX_COLORS, egui::Button::new("+ Add color")).clicked() {
            let c = if ed.primary > 0 { s.color(ed.primary) } else { [255, 255, 255, 255] };
            ed.add_color(s, c);
        }
    }));
    ui.separator();

    ui.label(RichText::new("Layers").strong());
    for i in (0..s.layers.len()).rev() {
        ui.horizontal(|ui| {
            changed |= ui.checkbox(&mut shown[i], "").on_hover_text("Show or hide (view only)").changed();
            ui.selectable_value(&mut ed.layer, i, &s.layers[i].name);
        });
    }
    ui.horizontal(|ui| {
        if ui.small_button("Add").clicked() {
            ed.add_layer(s, shown);
            changed = true;
        }
        if ui.add_enabled(s.layers.len() > 1, egui::Button::new("Delete").small()).clicked() {
            changed |= ed.delete_layer(s, shown);
        }
        if ui.small_button("Up").clicked() {
            changed |= ed.move_layer(s, shown, true);
        }
        if ui.small_button("Down").clicked() {
            changed |= ed.move_layer(s, shown, false);
        }
    });
    ui.separator();

    ui.label(RichText::new("Frames").strong());
    let n = s.frame_count();
    ui.horizontal(|ui| {
        if n > 1 && ui.button(if *playing { "Pause" } else { "Play" }).on_hover_text("Enter").clicked() {
            *playing = !*playing;
        }
        ui.label(format!("{} of {n}", *frame + 1));
        let mut ms = s.durations[*frame];
        let resp = ui.add(egui::DragValue::new(&mut ms).range(10..=10_000).suffix(" ms"));
        if resp.drag_started() || (resp.changed() && !resp.dragged()) {
            ed.checkpoint(s);
        }
        if ms != s.durations[*frame] {
            s.durations[*frame] = ms;
            ed.unsaved = true;
        }
    });
    if n > 1 {
        changed |= ui.add(egui::Slider::new(frame, 0..=n - 1).text("frame")).changed();
    }
    ui.horizontal(|ui| {
        if ui.small_button("Duplicate").clicked() {
            *frame = ed.duplicate_frame(s, *frame);
            changed = true;
        }
        if ui.add_enabled(n > 1, egui::Button::new("Delete").small()).clicked() && ed.delete_frame(s, *frame) {
            *frame = (*frame).min(s.frame_count() - 1);
            changed = true;
        }
    });
    for t in &s.tags {
        if ui.small_button(format!("{}  ({}–{})", t.name, t.start + 1, t.end + 1)).clicked() {
            *frame = t.start;
            changed = true;
        }
    }
    changed
}

enum ProjectAction {
    SetPalette(Vec<Rgba>),
    AddRamp(Ramp),
}

/// The project palette and ramps: pick project colors into the sprite, snap the sprite to them,
/// set the palette from this sprite, make ramps.
fn project_tools(ui: &mut egui::Ui, s: &mut Sprite, ed: &mut Editor, project: &mut Project, ramp_name: &mut String, changed: &mut bool) -> Option<ProjectAction> {
    let mut action = None;
    ui.label(RichText::new("Project palette").strong());
    match &project.palette {
        Some(pal) => {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
                for &c in pal {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::click());
                    ui.painter().rect_filled(rect, 2.0, color32(c));
                    if resp.on_hover_text(format!("{}: click to draw with it", to_hex(c))).clicked() {
                        match s.palette.iter().position(|&p| p == c) {
                            Some(i) => ed.primary = i as u8 + 1,
                            None => {
                                ed.add_color(s, c);
                            }
                        }
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.checkbox(&mut project.lock, "Lock").on_hover_text("Only project colors can be added to sprites");
                let off = s.palette.iter().filter(|c| !pal.contains(c)).count();
                if ui.add_enabled(off > 0, egui::Button::new(format!("Snap {off} colors")).small()).on_hover_text("Replace each sprite color that isn't in the project palette with the nearest one").clicked() {
                    ed.checkpoint(s);
                    let labs: Vec<_> = pal.iter().map(|&c| pixelforge_core::pixelize::oklab::from_rgb([c[0], c[1], c[2]])).collect();
                    for c in s.palette.iter_mut().filter(|c| !pal.contains(c)) {
                        let i = pixelforge_core::pixelize::oklab::nearest(pixelforge_core::pixelize::oklab::from_rgb([c[0], c[1], c[2]]), &labs);
                        *c = [pal[i][0], pal[i][1], pal[i][2], c[3]];
                    }
                    *changed = true;
                }
                if ui.small_button("Set from this sprite").clicked() {
                    action = Some(ProjectAction::SetPalette(s.palette.clone()));
                }
            });
        }
        None => {
            ui.label(RichText::new("None yet. Imports and the color picker can be locked to one.").small().weak());
            if ui.add_enabled(!s.palette.is_empty(), egui::Button::new("Use this sprite's palette").small()).clicked() {
                action = Some(ProjectAction::SetPalette(s.palette.clone()));
            }
        }
    }
    ui.label(RichText::new("Ramps").strong()).on_hover_text("Named dark-to-light runs; pixelized textures can be mapped onto them");
    for r in &project.ramps {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(1.0, 1.0);
            for &c in &r.colors {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 1.0, color32(c));
            }
            ui.add_space(6.0);
            ui.label(&r.name);
        });
    }
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(ramp_name).hint_text("ramp name").desired_width(90.0));
        let ok = !ramp_name.trim().is_empty() && ed.primary > 0;
        if ui.add_enabled(ok, egui::Button::new("Ramp from 1st color").small()).on_hover_text("5 shades, hue-shifted (shadows cool, highlights warm)").clicked()
            && let Ok(hex) = pixelforge_core::palette::ramp_default(&to_hex(s.color(ed.primary)))
            && let Ok(colors) = hex.iter().map(|h| pixelforge_core::color::parse_hex(h)).collect::<pixelforge_core::Result<Vec<_>>>()
        {
            action = Some(ProjectAction::AddRamp(Ramp { name: ramp_name.trim().to_string(), colors, weights: vec![] }));
            ramp_name.clear();
        }
        if ui.add_enabled(!ramp_name.trim().is_empty() && s.palette.len() >= 2, egui::Button::new("From palette").small()).on_hover_text("This sprite's colors, dark to light").clicked() {
            let mut colors = s.palette.clone();
            colors.sort_by(|a, b| pixelforge_core::pixelize::oklab::from_rgb([a[0], a[1], a[2]])[0].total_cmp(&pixelforge_core::pixelize::oklab::from_rgb([b[0], b[1], b[2]])[0]));
            action = Some(ProjectAction::AddRamp(Ramp { name: ramp_name.trim().to_string(), colors, weights: vec![] }));
            ramp_name.clear();
        }
    });
    action
}

fn swatch(ui: &egui::Ui, rect: egui::Rect, s: &Sprite, idx: u8) {
    let p = ui.painter();
    if idx == 0 || s.color(idx)[3] < 255 {
        // Checker behind transparent colors.
        let half = rect.size() / 2.0;
        p.rect_filled(rect, 2.0, Color32::from_gray(204));
        p.rect_filled(egui::Rect::from_min_size(rect.min, half), 0.0, Color32::from_gray(150));
        p.rect_filled(egui::Rect::from_min_size(rect.min + half, half), 0.0, Color32::from_gray(150));
    }
    if idx > 0 {
        p.rect_filled(rect, 2.0, color32(s.color(idx)));
    }
    p.rect_stroke(rect, 2.0, egui::Stroke::new(1.0, Color32::from_gray(60)), egui::StrokeKind::Inside);
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting && self.unsaved() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pending = Some(Pending::Quit);
        }
        if self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.check_files(now);
        if let Some(p) = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf())) {
            self.start_import(&p);
        }
        if self.pending.is_none() && self.import.is_none() && !self.show_assets {
            self.shortcuts(&ctx);
        }
        self.animate(&ctx);
        self.window_title(&ctx);
        ctx.request_repaint_after(std::time::Duration::from_millis(500));

        let mut hover_text = String::new();
        egui::Panel::left("files").default_size(230.0).show(ui, |ui| self.files_panel(ui));
        egui::Panel::right("inspector").default_size(280.0).show(ui, |ui| self.inspector(ui));
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(&self.status);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(format!("{}%", (self.view.zoom * 100.0) as u32));
                    ui.label(RichText::new(&hover_text).monospace());
                });
            });
        });
        let mut warn = None;
        let pending = self.pending.is_some() || self.import.is_some();
        egui::CentralPanel::no_frame().show(ui, |ui| {
            if self.dir.is_none() {
                ui.centered_and_justified(|ui| ui.label("Open a pixelforge folder (the one with your sprite .json files) to begin."));
                return;
            }
            if self.show_assets {
                let dir = self.dir.clone().expect("checked above");
                self.assets.refresh(&dir, &self.docs);
                let act = egui::Frame::new().inner_margin(8.0).show(ui, |ui| self.assets.grid(ui, &dir, &self.checker)).inner;
                if let Some(a) = act {
                    self.assets_action(a);
                }
                return;
            }
            let Some(o) = &mut self.open else {
                ui.centered_and_justified(|ui| ui.label("Pick a sprite or map on the left."));
                return;
            };
            if o.texture.is_none() {
                o.texture = Some(ctx.load_texture("doc", ColorImage::new([1, 1], vec![Color32::TRANSPARENT]), TextureOptions::NEAREST));
                o.dirty = true;
            }
            let tex = o.texture.clone().expect("set above");
            if o.dirty {
                Self::refresh(o, &tex);
            }
            let overlay = match &mut o.doc {
                Doc::Sprite { s, .. } => canvas::Overlay { grid: self.grid, tile_grid: s.tile_size, pixel_cursor: true, ..Default::default() },
                Doc::Map { m, ts, top_level, ed, .. } => {
                    let mut ov = ed.overlay(&ctx, m, ts, *top_level);
                    if m.orientation == Orientation::Orthogonal && self.grid {
                        ov.tile_grid = ts.tile_size;
                    }
                    ov
                }
            };
            let hover = canvas::show(ui, &mut self.view, &tex, &self.checker, &overlay, true);
            if !pending {
                warn = Self::paint(o, &ctx, &hover);
            }
            if o.dirty {
                // Show this frame's paint right away.
                Self::refresh(o, &tex);
            }
            if let Some((x, y)) = hover.pixel {
                hover_text = match &o.doc {
                    Doc::Sprite { s, frame, shown, .. } => {
                        let idx = Editor::pick(s, *frame, shown, x as i64, y as i64).unwrap_or(0);
                        format!("{x}, {y}   {}", if idx == 0 { "transparent".into() } else { to_hex(s.color(idx)) })
                    }
                    Doc::Map { .. } => String::new(),
                };
            }
            if let Doc::Map { m, top_level, ed, .. } = &o.doc
                && let Some((x, y)) = ed.hover.filter(|&(x, y)| x >= 0 && y >= 0 && (x as usize) < m.cols && (y as usize) < m.rows)
            {
                let (x, y) = (x as usize, y as usize);
                let layers = m.level_layers(*top_level);
                hover_text = match pixelforge_core::mapedit::top_layer_at(layers, m.cols, x, y) {
                    Some(li) => format!("cell {x}, {y}   tile {} on \"{}\"", layers[li].cells[y * m.cols + x], layers[li].name),
                    None => format!("cell {x}, {y}   empty"),
                };
            }
        });
        if let Some(w) = warn {
            self.status = w;
        }
        self.import_dialog(&ctx);
        self.generate_dialog(&ctx);
        self.unsaved_dialog(&ctx);
    }
}
