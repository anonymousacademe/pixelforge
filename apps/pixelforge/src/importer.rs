//! Import an image and pixelize it: the dialog with a live preview (source with grid and slices |
//! result at 1× and zoomed), the main pipeline options, palette lock and sheet slicing.
//! Settings are stored in the sprite, so "Re-run pixelize" opens the dialog as it was.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, TextureOptions, Vec2, pos2, vec2};
use pixelforge_core::color::to_hex;
use pixelforge_core::pixelize::{
    Background, Dither, GridMode, Layout, Outline, PaletteMode, PixelizeOptions, Pixelized, Recipe, Rect as PxRect, RgbaImage, Slicing, SourceKind, Target, presets,
};
use pixelforge_core::workspace::{self, DocEntry, DocKind};
use pixelforge_core::{Rgba, Sprite};
use pixelforge_render::composite;

/// Where the colours come from.
#[derive(Clone, Debug, PartialEq)]
pub enum PaletteChoice {
    /// The image's own colours, at most this many.
    Own(usize),
    /// The project palette (`.pixelforge/project.json`).
    Project,
    /// Another sprite's or tileset's palette.
    Sprite(String),
    /// A built-in palette (pico-8, endesga-32, ...).
    Named(String),
    /// The project's material ramps.
    Ramps,
    /// Whatever the stored recipe used (re-runs).
    AsBefore(PaletteMode),
}

impl PaletteChoice {
    fn label(&self) -> String {
        match self {
            PaletteChoice::Own(_) => "Own colours".into(),
            PaletteChoice::Project => "Project palette".into(),
            PaletteChoice::Sprite(n) => format!("Palette of {n}"),
            PaletteChoice::Named(n) => n.clone(),
            PaletteChoice::Ramps => "Project ramps".into(),
            PaletteChoice::AsBefore(_) => "As last time".into(),
        }
    }

    fn resolve(&self, dir: &Path) -> Result<PaletteMode, String> {
        let err = |e: pixelforge_core::Error| e.to_string();
        Ok(match self {
            PaletteChoice::Own(n) => PaletteMode::Own { max: *n },
            PaletteChoice::Project => PaletteMode::Lock(presets::project_palette(dir).map_err(err)?.ok_or("this project has no palette yet: set one from a sprite (inspector, Project palette)")?),
            PaletteChoice::Sprite(n) => PaletteMode::Lock(workspace::load_sprite(dir, n).map_err(err)?.palette),
            PaletteChoice::Named(n) => PaletteMode::Lock(presets::named_palette(n).ok_or(format!("unknown palette {n}"))?),
            PaletteChoice::Ramps => {
                let r = presets::project_ramps(dir).map_err(err)?;
                if r.is_empty() {
                    return Err("this project has no ramps yet: make one in the inspector (Project palette)".into());
                }
                PaletteMode::Ramps(r)
            }
            PaletteChoice::AsBefore(m) => m.clone(),
        })
    }
}

/// How a sheet is cut up, as edited in the dialog.
#[derive(Clone, Debug, PartialEq)]
pub enum SliceChoice {
    /// One image, one sprite frame.
    None,
    Grid { cols: usize, rows: usize, offset: (usize, usize), gutter: (usize, usize) },
    /// On transparent gutters (or removed backdrop) at least `gap` px wide.
    Auto { gap: usize },
    AsBefore(Vec<PxRect>),
}

impl SliceChoice {
    fn slicing(&self) -> Option<Slicing> {
        match self {
            SliceChoice::None => None,
            SliceChoice::Grid { cols, rows, offset, gutter } => Some(Slicing::Grid { cols: *cols, rows: *rows, offset: *offset, gutter: *gutter }),
            SliceChoice::Auto { gap } => Some(Slicing::Auto { gap: *gap }),
            SliceChoice::AsBefore(r) => Some(Slicing::Rects(r.clone())),
        }
    }

    fn from(s: Option<&Slicing>) -> SliceChoice {
        match s {
            None => SliceChoice::None,
            Some(Slicing::Grid { cols, rows, offset, gutter }) => SliceChoice::Grid { cols: *cols, rows: *rows, offset: *offset, gutter: *gutter },
            Some(Slicing::Auto { gap }) => SliceChoice::Auto { gap: *gap },
            Some(Slicing::Rects(r)) => SliceChoice::AsBefore(r.clone()),
        }
    }
}

/// What the dialog asked for when it closed.
pub enum Outcome {
    Cancel,
    /// Write a new sprite file (or overwrite one) and open it.
    Create(Box<Sprite>),
    /// Replace the open sprite (an undoable edit).
    Replace(Box<Sprite>),
}

pub struct Import {
    pub path: PathBuf,
    src: RgbaImage,
    lossy: bool,
    pub recipe: Recipe,
    pub name: String,
    pub palette: PaletteChoice,
    pub slicing: SliceChoice,
    /// Re-running on the open sprite: the result replaces it instead of making a file.
    pub replace: bool,
    /// The last result (or why there is none) and how long it took.
    pub result: Option<Result<Pixelized, String>>,
    pub ms: u128,
    slices: Vec<PxRect>,
    stale: bool,
    src_tex: Option<TextureHandle>,
    out_tex: Option<TextureHandle>,
    out_frame: usize,
    preset: String,
}

/// A file name for a sprite made from `path`: lower case letters, digits, `_` and `-`.
pub fn sprite_name(path: &Path) -> String {
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    let name: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    if name.is_empty() { "imported".into() } else { name }
}

impl Import {
    /// Read `path` (PNG, JPEG or WebP) for a new sprite.
    pub fn open(path: &Path, dir: &Path) -> Result<Import, String> {
        let mut options = PixelizeOptions::default();
        let palette = match presets::project_palette(dir) {
            Ok(Some(_)) => PaletteChoice::Project,
            _ => PaletteChoice::Own(16),
        };
        // Characters are the common case in an RPG: 16×24 with an outline.
        presets::apply_preset("char16x24", &mut options).map_err(|e| e.to_string())?;
        let recipe = Recipe::new(Recipe::source_for(path, dir), options);
        let mut imp = Import::with(path, recipe, sprite_name(path))?;
        imp.palette = palette;
        imp.preset = "char16x24".into();
        Ok(imp)
    }

    /// Re-run a sprite's stored recipe; the result replaces the sprite.
    pub fn rerun(s: &Sprite, dir: &Path) -> Result<Import, String> {
        let recipe = Recipe::of(s).ok_or("this sprite wasn't pixelized from an image")?;
        let path = recipe.source_path(dir);
        let mut imp = Import::with(&path, recipe, s.name.clone())?;
        imp.replace = true;
        Ok(imp)
    }

    fn with(path: &Path, recipe: Recipe, name: String) -> Result<Import, String> {
        let decoded = pixelforge_render::decode::decode_file(path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
        let src = RgbaImage::from_raw(decoded.image.width, decoded.image.height, decoded.image.data).map_err(|e| e.to_string())?;
        let palette = PaletteChoice::AsBefore(recipe.options.palette.clone());
        let slicing = SliceChoice::from(recipe.slicing.as_ref());
        Ok(Import {
            path: path.to_path_buf(),
            src,
            lossy: decoded.lossy,
            recipe,
            name,
            palette,
            slicing,
            replace: false,
            result: None,
            ms: 0,
            slices: vec![],
            stale: true,
            src_tex: None,
            out_tex: None,
            out_frame: 0,
            preset: String::new(),
        })
    }

    /// Ask for a new preview.
    pub fn changed(&mut self) {
        self.stale = true;
    }

    /// Run the pipeline with the current settings (if anything changed).
    pub fn update(&mut self, dir: &Path) {
        if !self.stale {
            return;
        }
        self.stale = false;
        let started = std::time::Instant::now();
        self.recipe.options.jpeg = self.lossy;
        self.recipe.slicing = self.slicing.slicing();
        let out = run_with(self, dir);
        self.ms = started.elapsed().as_millis();
        match out {
            Ok((r, slices)) => {
                self.slices = slices;
                self.out_frame = self.out_frame.min(r.sprite.frame_count() - 1);
                self.result = Some(Ok(r));
            }
            Err(e) => {
                self.slices.clear();
                self.result = Some(Err(e));
            }
        }
        self.out_tex = None;
    }

    pub fn sprite(&self) -> Option<&Sprite> {
        self.result.as_ref().and_then(|r| r.as_ref().ok()).map(|r| &r.sprite)
    }
}

/// The pipeline run behind [`Import::update`].
fn run_with(imp: &mut Import, dir: &Path) -> Result<(Pixelized, Vec<PxRect>), String> {
    imp.recipe.options.palette = imp.palette.resolve(dir)?;
    let r = imp.recipe.apply(&imp.src, &imp.name).map_err(|e| e.to_string())?;
    let slices = match &imp.recipe.slicing {
        Some(s) => {
            let img = match imp.recipe.crop {
                Some(c) => imp.src.crop(c.x, c.y, c.w, c.h),
                None => imp.src.clone(),
            };
            s.rects(&img, &imp.recipe.options).map_err(|e| e.to_string())?
        }
        None => vec![],
    };
    Ok((r, slices))
}

// --- the dialog ------------------------------------------------------------------------------

const SOURCES: [(SourceKind, &str, &str); 5] = [
    (SourceKind::Illustration, "Illustration", "A high-res drawing: median colour per output pixel"),
    (SourceKind::PixelStyled, "Pixel-styled", "AI \"pixel art\": find its pixel grid if it is clear enough"),
    (SourceKind::Sketch, "Sketch", "Ink on paper"),
    (SourceKind::Texture, "Texture", "A fill texture for tiles: area mean, edge to edge"),
    (SourceKind::TruePixels, "True pixels", "Already pixel art, maybe scaled up by a whole number"),
];

/// Show the dialog; returns what to do when it closes.
pub fn show(ctx: &egui::Context, imp: &mut Import, dir: &Path, docs: &[DocEntry], checker: &TextureHandle) -> Option<Outcome> {
    imp.update(dir);
    let mut out = None;
    let mut open = true;
    let title = if imp.replace { format!("Re-run pixelize: {}", imp.name) } else { "Import image".to_string() };
    egui::Window::new(title).id(egui::Id::unique("import")).open(&mut open).default_size([1040.0, 660.0]).collapsible(false).show(ctx, |ui| {
        let file = imp.path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        ui.label(format!("{file}  ·  {} × {} px{}", imp.src.width, imp.src.height, if imp.lossy { "  ·  lossy (stricter grid check)" } else { "" }));
        ui.horizontal(|ui| {
            if !imp.replace {
                ui.label("Name");
                if ui.add(egui::TextEdit::singleline(&mut imp.name).desired_width(160.0)).changed() {
                    imp.name = imp.name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
                }
            }
            let exists = !imp.replace && workspace::sprite_path(dir, &imp.name).exists();
            let ok = imp.sprite().is_some() && !imp.name.is_empty();
            let label = if imp.replace {
                "Apply"
            } else if exists {
                "Replace sprite"
            } else {
                "Create sprite"
            };
            if ui.add_enabled(ok, egui::Button::new(label)).clicked()
                && let Some(s) = imp.sprite()
            {
                let mut s = Box::new(s.clone());
                if !imp.replace {
                    s.name.clone_from(&imp.name);
                }
                out = Some(if imp.replace { Outcome::Replace(s) } else { Outcome::Create(s) });
            }
            if exists {
                ui.label(RichText::new(format!("{}.json exists and will be overwritten", imp.name)).color(Color32::from_rgb(230, 160, 60)));
            }
            if ui.button("Cancel").clicked() {
                out = Some(Outcome::Cancel);
            }
        });
        ui.separator();
        let mut changed = false;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(300.0);
                egui::ScrollArea::vertical().id_salt("import-controls").max_height(520.0).show(ui, |ui| {
                    changed |= controls(ui, imp, docs);
                });
            });
            ui.separator();
            ui.vertical(|ui| previews(ui, imp, checker, &mut changed));
        });
        if changed {
            imp.changed();
        }
    });
    if !open {
        out = Some(Outcome::Cancel);
    }
    out
}

fn combo<T: PartialEq + Clone>(ui: &mut egui::Ui, id: &str, value: &mut T, options: &[(T, &str)]) -> bool {
    let shown = options.iter().find(|(v, _)| v == value).map_or("", |(_, l)| l);
    let mut changed = false;
    egui::ComboBox::from_id_salt(id).selected_text(shown).width(170.0).show_ui(ui, |ui| {
        for (v, l) in options {
            changed |= ui.selectable_value(value, v.clone(), *l).changed();
        }
    });
    changed
}

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).strong());
}

/// The option controls; returns whether anything changed.
fn controls(ui: &mut egui::Ui, imp: &mut Import, docs: &[DocEntry]) -> bool {
    let mut changed = false;
    let o = &mut imp.recipe.options;

    heading(ui, "Preset");
    let mut preset = imp.preset.clone();
    egui::ComboBox::from_id_salt("preset").selected_text(if preset.is_empty() { "custom" } else { preset.as_str() }).width(170.0).show_ui(ui, |ui| {
        for (name, what) in presets::SIZE_PRESETS {
            ui.selectable_value(&mut preset, name.to_string(), *name).on_hover_text(*what);
        }
    });
    if preset != imp.preset {
        if presets::apply_preset(&preset, o).is_ok() {
            changed = true;
        }
        imp.preset = preset;
    }

    heading(ui, "Source");
    let before = o.source;
    egui::ComboBox::from_id_salt("source").selected_text(SOURCES.iter().find(|s| s.0 == o.source).map_or("", |s| s.1)).width(170.0).show_ui(ui, |ui| {
        for (k, l, what) in SOURCES {
            ui.selectable_value(&mut o.source, k, l).on_hover_text(what);
        }
    });
    changed |= o.source != before;

    heading(ui, "Size");
    let (mut kind, (mut w, mut h)) = match o.target {
        Target::Fit { w, h } => (0, (w, h)),
        Target::Exact { w, h } => (1, (w, h)),
        Target::Native => (2, (32, 32)),
        Target::Scale(_) => (2, (32, 32)),
    };
    let k0 = kind;
    ui.horizontal(|ui| {
        ui.selectable_value(&mut kind, 0, "Fit").on_hover_text("Keep the aspect, fit inside the size");
        ui.selectable_value(&mut kind, 1, "Exact").on_hover_text("Stretch edge to edge (tiles)");
        ui.selectable_value(&mut kind, 2, "Native").on_hover_text("One pixel per detected grid cell");
    });
    let (w0, h0) = (w, h);
    if kind < 2 {
        ui.horizontal(|ui| {
            ui.add(egui::DragValue::new(&mut w).range(1..=512));
            ui.label("×");
            ui.add(egui::DragValue::new(&mut h).range(1..=512));
            ui.label("px");
        });
    }
    if kind != k0 || (w, h) != (w0, h0) {
        o.target = match kind {
            0 => Target::Fit { w, h },
            1 => Target::Exact { w, h },
            _ => Target::Native,
        };
        imp.preset.clear();
        changed = true;
    }
    if matches!(o.target, Target::Fit { .. }) {
        ui.horizontal(|ui| {
            ui.label("Margin");
            changed |= ui.add(egui::DragValue::new(&mut o.margin).range(0..=8).suffix(" px")).changed();
        });
    }

    heading(ui, "Pixel grid");
    let mut gmode = match o.grid {
        GridMode::Auto { .. } => 0,
        GridMode::Manual { .. } => 1,
        GridMode::Off => 2,
    };
    let g0 = gmode;
    ui.horizontal(|ui| {
        ui.selectable_value(&mut gmode, 0, "Detect");
        ui.selectable_value(&mut gmode, 1, "Manual").on_hover_text("Drag on the source to move it");
        ui.selectable_value(&mut gmode, 2, "Off");
    });
    if gmode != g0 {
        let found = imp.result.as_ref().and_then(|r| r.as_ref().ok()).and_then(|r| r.grid).map(|g| g.grid);
        o.grid = match gmode {
            0 => GridMode::Auto { min_conf: None },
            1 => GridMode::Manual { period: found.map_or(8.0, |g| g.period), phase: found.map_or((0.0, 0.0), |g| g.phase) },
            _ => GridMode::Off,
        };
        changed = true;
    }
    if let GridMode::Manual { period, phase } = &mut o.grid {
        ui.horizontal(|ui| {
            ui.label("Period");
            changed |= ui.add(egui::DragValue::new(period).range(2.0..=128.0).speed(0.02).max_decimals(2)).changed();
            ui.label("Phase");
            changed |= ui.add(egui::DragValue::new(&mut phase.0).speed(0.05).max_decimals(1)).changed();
            changed |= ui.add(egui::DragValue::new(&mut phase.1).speed(0.05).max_decimals(1)).changed();
        });
    }

    heading(ui, "Background");
    let mut bkind = match o.background {
        Background::Auto => 0,
        Background::Alpha => 1,
        Background::Key { .. } => 2,
        Background::Keep => 3,
    };
    let b0 = bkind;
    changed |= combo(ui, "background", &mut bkind, &[(0, "Auto (alpha or border flood)"), (1, "Alpha only"), (2, "Key colour"), (3, "Keep")]);
    if bkind != b0 {
        o.background = match bkind {
            0 => Background::Auto,
            1 => Background::Alpha,
            2 => Background::Key { color: corner(&imp.src), tol: 0.1 },
            _ => Background::Keep,
        };
    }
    if let Background::Key { color, tol } = &mut o.background {
        ui.horizontal(|ui| {
            let mut c = Color32::from_rgb(color[0], color[1], color[2]);
            if ui.color_edit_button_srgba(&mut c).changed() {
                *color = [c.r(), c.g(), c.b(), 255];
                changed = true;
            }
            ui.label("tolerance");
            changed |= ui.add(egui::DragValue::new(tol).range(0.01..=0.5).speed(0.002).max_decimals(3)).changed();
        });
    }

    heading(ui, "Palette");
    let mut choices: Vec<(PaletteChoice, String)> = vec![
        (PaletteChoice::Own(match imp.palette {
            PaletteChoice::Own(n) => n,
            _ => 16,
        }), "Own colours".into()),
        (PaletteChoice::Project, "Project palette".into()),
        (PaletteChoice::Ramps, "Project ramps".into()),
    ];
    if let PaletteChoice::AsBefore(_) = &imp.palette {
        choices.insert(0, (imp.palette.clone(), "As last time".into()));
    }
    for (n, _) in presets::PALETTES {
        choices.push((PaletteChoice::Named(n.to_string()), format!("Built-in: {n}")));
    }
    for d in docs.iter().filter(|d| d.kind == DocKind::Sprite) {
        choices.push((PaletteChoice::Sprite(d.name.clone()), format!("Sprite: {}", d.name)));
    }
    let before = imp.palette.clone();
    egui::ComboBox::from_id_salt("palette").selected_text(imp.palette.label()).width(170.0).height(320.0).show_ui(ui, |ui| {
        for (c, l) in &choices {
            ui.selectable_value(&mut imp.palette, c.clone(), l);
        }
    });
    if let PaletteChoice::Own(n) = &mut imp.palette {
        ui.horizontal(|ui| {
            ui.label("At most");
            changed |= ui.add(egui::DragValue::new(n).range(2..=pixelforge_core::color::MAX_COLORS)).changed();
            ui.label("colours");
        });
    }
    changed |= imp.palette != before;
    let o = &mut imp.recipe.options;
    if matches!(imp.palette, PaletteChoice::Project | PaletteChoice::Named(_) | PaletteChoice::Sprite(_)) {
        ui.horizontal(|ui| {
            ui.label("Contrast lift");
            changed |= ui.add(egui::DragValue::new(&mut o.lift).range(0.0..=2.0).speed(0.01).max_decimals(2)).on_hover_text("0 = off").changed();
        });
    }
    ui.horizontal(|ui| {
        ui.label("Dither");
        changed |= combo(ui, "dither", &mut o.dither, &[(Dither::None, "None"), (Dither::Ordered2x2, "Ordered 2×2"), (Dither::FloydSteinberg, "Floyd–Steinberg")]);
    });

    heading(ui, "Outline");
    let mut okind = match o.outline {
        Outline::None => 0,
        Outline::Darkest => 1,
        Outline::Selective => 2,
        Outline::Color(_) => 3,
    };
    let k0 = okind;
    changed |= combo(ui, "outline", &mut okind, &[(0, "None"), (1, "Darkest colour"), (2, "Selective (darker shade)"), (3, "Colour")]);
    if okind != k0 {
        o.outline = match okind {
            0 => Outline::None,
            1 => Outline::Darkest,
            2 => Outline::Selective,
            _ => Outline::Color([24, 20, 37, 255]),
        };
    }
    if let Outline::Color(c) = &mut o.outline {
        let mut col = Color32::from_rgb(c[0], c[1], c[2]);
        if ui.color_edit_button_srgba(&mut col).changed() {
            *c = [col.r(), col.g(), col.b(), 255];
            changed = true;
        }
    }

    heading(ui, "Cleanup");
    changed |= ui.checkbox(&mut o.cleanup.orphans, "Fix lone pixels").changed();
    changed |= ui.checkbox(&mut o.cleanup.halo_erode, "Trim the edge halo").changed();
    ui.horizontal(|ui| {
        ui.label("Drop specks under");
        changed |= ui.add(egui::DragValue::new(&mut o.cleanup.min_island).range(0..=64).suffix(" px")).changed();
    });

    heading(ui, "Crop");
    let mut crop = imp.recipe.crop.is_some();
    if ui.checkbox(&mut crop, "Use part of the image").on_hover_text("e.g. without a watermark strip").changed() {
        imp.recipe.crop = crop.then(|| PxRect::new(0, 0, imp.src.width, imp.src.height));
        changed = true;
    }
    if let Some(c) = &mut imp.recipe.crop {
        let (sw, sh) = (imp.src.width, imp.src.height);
        ui.horizontal(|ui| {
            changed |= ui.add(egui::DragValue::new(&mut c.x).range(0..=sw - 1).prefix("x ")).changed();
            changed |= ui.add(egui::DragValue::new(&mut c.y).range(0..=sh - 1).prefix("y ")).changed();
            changed |= ui.add(egui::DragValue::new(&mut c.w).range(1..=sw).prefix("w ")).changed();
            changed |= ui.add(egui::DragValue::new(&mut c.h).range(1..=sh).prefix("h ")).changed();
        });
        *c = c.clip(sw, sh);
    }

    heading(ui, "Sheet");
    let mut skind = match imp.slicing {
        SliceChoice::None => 0,
        SliceChoice::Grid { .. } => 1,
        SliceChoice::Auto { .. } => 2,
        SliceChoice::AsBefore(_) => 3,
    };
    let s0 = skind;
    let mut opts: Vec<(usize, &str)> = vec![(0, "One image"), (1, "Grid"), (2, "Auto (gaps between)")];
    if s0 == 3 {
        opts.push((3, "As last time"));
    }
    changed |= combo(ui, "slicing", &mut skind, &opts);
    if skind != s0 {
        imp.slicing = match skind {
            0 => SliceChoice::None,
            1 => SliceChoice::Grid { cols: 4, rows: 1, offset: (0, 0), gutter: (0, 0) },
            2 => SliceChoice::Auto { gap: 4 },
            _ => imp.slicing.clone(),
        };
    }
    match &mut imp.slicing {
        SliceChoice::Grid { cols, rows, offset, gutter } => {
            egui::Grid::new("slice-grid").num_columns(3).show(ui, |ui| {
                ui.label("Cells");
                changed |= ui.add(egui::DragValue::new(cols).range(1..=64).suffix(" cols")).changed();
                changed |= ui.add(egui::DragValue::new(rows).range(1..=64).suffix(" rows")).changed();
                ui.end_row();
                ui.label("Offset");
                changed |= ui.add(egui::DragValue::new(&mut offset.0).range(0..=4096)).changed();
                changed |= ui.add(egui::DragValue::new(&mut offset.1).range(0..=4096)).changed();
                ui.end_row();
                ui.label("Gutter");
                changed |= ui.add(egui::DragValue::new(&mut gutter.0).range(0..=512)).changed();
                changed |= ui.add(egui::DragValue::new(&mut gutter.1).range(0..=512)).changed();
                ui.end_row();
            });
        }
        SliceChoice::Auto { gap } => {
            ui.horizontal(|ui| {
                ui.label("Gap at least");
                changed |= ui.add(egui::DragValue::new(gap).range(1..=256).suffix(" px")).changed();
            });
        }
        _ => {}
    }
    if !matches!(imp.slicing, SliceChoice::None) {
        let mut tiles = matches!(imp.recipe.layout, Layout::Tiles { .. });
        ui.horizontal(|ui| {
            changed |= ui.radio_value(&mut tiles, false, "Frames").on_hover_text("One animation frame per slice, on a common baseline").changed();
            changed |= ui.radio_value(&mut tiles, true, "Tiles").on_hover_text("One tileset image, slices as tiles").changed();
        });
        let cols = match imp.recipe.layout {
            Layout::Tiles { columns } => columns,
            Layout::Frames => match imp.slicing {
                SliceChoice::Grid { cols, .. } => cols,
                _ => 8,
            },
        };
        imp.recipe.layout = if tiles { Layout::Tiles { columns: cols } } else { Layout::Frames };
        if let Layout::Tiles { columns } = &mut imp.recipe.layout {
            ui.horizontal(|ui| {
                ui.label("Tiles per row");
                changed |= ui.add(egui::DragValue::new(columns).range(1..=64)).changed();
            });
        }
    }
    changed
}

/// The top-left pixel, a fair first guess for a key colour.
fn corner(img: &RgbaImage) -> Rgba {
    let p = img.pixel(0, 0);
    [p[0], p[1], p[2], 255]
}

fn texture(ctx: &egui::Context, name: &str, w: usize, h: usize, rgba: &[u8]) -> TextureHandle {
    ctx.load_texture(name, ColorImage::from_rgba_unmultiplied([w, h], rgba), TextureOptions::NEAREST)
}

/// An image fitted into `room` (scaled by `scale` if given), on a checker. Returns its rect.
fn picture(ui: &mut egui::Ui, tex: &TextureHandle, checker: &TextureHandle, room: Vec2, scale: Option<f32>, sense: Sense) -> (Rect, egui::Response) {
    let [w, h] = tex.resolution();
    let size = vec2(w as f32, h as f32);
    let s = scale.unwrap_or_else(|| (room.x / size.x).min(room.y / size.y));
    let (rect, resp) = ui.allocate_exact_size(size * s, sense);
    let tiles = (rect.size() / 8.0).max(vec2(1.0, 1.0));
    ui.painter().image(checker.id(), rect, Rect::from_min_max(Pos2::ZERO, pos2(tiles.x / 2.0, tiles.y / 2.0)), Color32::WHITE);
    ui.painter().image(tex.id(), rect, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
    (rect, resp)
}

fn previews(ui: &mut egui::Ui, imp: &mut Import, checker: &TextureHandle, changed: &mut bool) {
    let ctx = ui.ctx().clone();
    let src_tex = imp.src_tex.get_or_insert_with(|| texture(&ctx, "import-src", imp.src.width, imp.src.height, &imp.src.data)).clone();
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new("Source").strong());
            let (rect, resp) = picture(ui, &src_tex, checker, vec2(380.0, 380.0), None, Sense::drag());
            source_overlay(ui, imp, rect, &resp, changed);
        });
        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.label(RichText::new("Result").strong());
            match &imp.result {
                Some(Ok(r)) => {
                    let s = &r.sprite;
                    let frames = s.frame_count();
                    imp.out_frame = imp.out_frame.min(frames - 1);
                    let tex = match &imp.out_tex {
                        Some(t) => t.clone(),
                        None => {
                            let img = composite(s, imp.out_frame, None);
                            let t = texture(&ctx, "import-out", img.width, img.height, &img.data);
                            imp.out_tex = Some(t.clone());
                            t
                        }
                    };
                    let zoom = ((300.0 / s.width.max(s.height) as f32).floor()).clamp(1.0, 16.0);
                    ui.horizontal_top(|ui| {
                        picture(ui, &tex, checker, Vec2::ZERO, Some(1.0), Sense::hover());
                        ui.add_space(6.0);
                        picture(ui, &tex, checker, Vec2::ZERO, Some(zoom), Sense::hover());
                    });
                    ui.label(format!("{} × {} px, {} colours, {} frame{}  ·  {} ms", s.width, s.height, s.palette.len(), frames, if frames == 1 { "" } else { "s" }, imp.ms));
                    if frames > 1 && ui.add(egui::Slider::new(&mut imp.out_frame, 0..=frames - 1).text("frame")).changed() {
                        imp.out_tex = None;
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(1.0, 1.0);
                        for &c in &s.palette {
                            let (rect, resp) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                            ui.painter().rect_filled(rect, 1.0, Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]));
                            resp.on_hover_text(to_hex(c));
                        }
                    });
                    for n in &r.notes {
                        ui.label(RichText::new(n).small().weak());
                    }
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(e).color(Color32::from_rgb(230, 110, 90)));
                }
                None => {
                    ui.label("…");
                }
            }
        });
    });
}

/// Crop, slices and the pixel grid over the source; dragging moves a manual grid.
fn source_overlay(ui: &egui::Ui, imp: &mut Import, rect: Rect, resp: &egui::Response, changed: &mut bool) {
    let scale = rect.width() / imp.src.width as f32;
    let (cx, cy) = imp.recipe.crop.map_or((0, 0), |c| (c.x, c.y));
    let to_screen = |x: f32, y: f32| rect.min + vec2(x, y) * scale;
    let painter = ui.painter().with_clip_rect(rect);
    if let Some(c) = imp.recipe.crop {
        let r = Rect::from_min_max(to_screen(c.x as f32, c.y as f32), to_screen((c.x + c.w) as f32, (c.y + c.h) as f32));
        painter.rect_stroke(r, 0.0, Stroke::new(1.5, Color32::from_rgb(255, 200, 0)), egui::StrokeKind::Outside);
    }
    for s in &imp.slices {
        let r = Rect::from_min_max(to_screen((cx + s.x) as f32, (cy + s.y) as f32), to_screen((cx + s.x + s.w) as f32, (cy + s.y + s.h) as f32));
        painter.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::from_rgb(0, 220, 255)), egui::StrokeKind::Inside);
    }
    // The grid that was found (or given), if it was used and its cells are big enough to see.
    let grid = match imp.recipe.options.grid {
        GridMode::Manual { period, phase } => Some((period, phase, true)),
        _ => imp.result.as_ref().and_then(|r| r.as_ref().ok()).and_then(|r| r.grid).filter(|g| g.used).map(|g| (g.grid.period, g.grid.phase, false)),
    };
    if imp.slices.is_empty()
        && let Some((period, phase, manual)) = grid
        && period * scale >= 3.0
    {
        let color = if manual { Color32::from_rgba_unmultiplied(255, 120, 0, 150) } else { Color32::from_rgba_unmultiplied(0, 255, 120, 110) };
        let (w, h) = imp.recipe.crop.map_or((imp.src.width, imp.src.height), |c| (c.w, c.h));
        let start = |ph: f32| ph.rem_euclid(period);
        let mut x = start(phase.0);
        while x < w as f32 {
            painter.line_segment([to_screen(cx as f32 + x, cy as f32), to_screen(cx as f32 + x, (cy + h) as f32)], Stroke::new(1.0, color));
            x += period;
        }
        let mut y = start(phase.1);
        while y < h as f32 {
            painter.line_segment([to_screen(cx as f32, cy as f32 + y), to_screen((cx + w) as f32, cy as f32 + y)], Stroke::new(1.0, color));
            y += period;
        }
    }
    if let GridMode::Manual { phase, .. } = &mut imp.recipe.options.grid
        && resp.dragged()
    {
        let d = resp.drag_delta() / scale;
        phase.0 += d.x;
        phase.1 += d.y;
        *changed = true;
    }
}
