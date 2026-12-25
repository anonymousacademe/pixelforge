//! The Assets view: every sprite, tileset and map as a thumbnail grid with filters, and the
//! selected asset's details (metadata, which maps use it, rename, delete) in the inspector.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eframe::egui::{self, Color32, ColorImage, RichText, Stroke, TextureHandle, TextureOptions};
use pixelforge_core::assets::{self, Asset, AssetKind, Index, STATUSES};
use pixelforge_core::workspace::DocEntry;
use pixelforge_core::{Sprite, Tilemap};
use pixelforge_render::{Image, RenderOptions, composite, render_map};

/// Largest side of a thumbnail texture, in pixels (maps are scaled down to it).
const THUMB_MAX: usize = 320;
const CELL: f32 = 112.0;

/// What the view asks the app to do.
pub enum Action {
    Open(DocEntry),
    Status(String),
    /// Open the Generate dialog, filled in from `request` (a variation), or to animate `animate`.
    Generate { request: Option<pixelforge_core::generate::Request>, animate: Option<String> },
    /// Files were renamed or deleted: rescan, close `gone` if it's the open document, show `message`.
    Changed { gone: PathBuf, message: String },
}

struct Thumb {
    modified: Option<SystemTime>,
    tex: TextureHandle,
    size: [usize; 2],
}

#[derive(Default)]
pub struct AssetsView {
    pub index: Index,
    stamp: Vec<(PathBuf, Option<SystemTime>)>,
    pub search: String,
    pub kind: Option<AssetKind>,
    pub tag: Option<String>,
    /// Some("") = no status set.
    pub status: Option<String>,
    pub source: Option<String>,
    pub unused: bool,
    pub selected: Option<(AssetKind, String)>,
    thumbs: HashMap<(PathBuf, usize), Thumb>,
    sprites: HashMap<PathBuf, (Option<SystemTime>, Sprite)>,
    hovered: Option<PathBuf>,
    pub tag_buf: String,
    pub rename_buf: String,
    pub confirm_delete: bool,
    show_problems: bool,
    /// Textures of generated candidates, by file and when it was written.
    candidates: HashMap<(PathBuf, Option<SystemTime>), TextureHandle>,
}

fn to_color_image(img: &Image) -> ColorImage {
    ColorImage::from_rgba_unmultiplied([img.width, img.height], &img.data)
}

/// Nearest-neighbour shrink so the larger side is at most `max`.
fn shrink(img: Image, max: usize) -> Image {
    let big = img.width.max(img.height);
    if big <= max {
        return img;
    }
    let (w, h) = ((img.width * max / big).max(1), (img.height * max / big).max(1));
    let mut out = Image::new(w, h);
    for y in 0..h {
        for x in 0..w {
            out.put(x, y, img.pixel(x * img.width / w, y * img.height / h));
        }
    }
    out
}

impl AssetsView {
    /// Re-index when any document was added, removed or changed.
    pub fn refresh(&mut self, dir: &Path, docs: &[DocEntry]) {
        let stamp: Vec<_> = docs.iter().map(|d| (d.path.clone(), crate::modified(&d.path))).collect();
        if stamp != self.stamp {
            self.index = assets::index(dir);
            self.stamp = stamp;
            if self.selected.as_ref().is_some_and(|(k, n)| self.index.get(*k, n).is_none()) {
                self.selected = None;
            }
        }
    }

    pub fn selected_asset(&self) -> Option<&Asset> {
        self.selected.as_ref().and_then(|(k, n)| self.index.get(*k, n))
    }

    fn visible(&self) -> Vec<&Asset> {
        self.index
            .assets
            .iter()
            .filter(|a| {
                a.matches(&self.search)
                    && self.kind.is_none_or(|k| a.kind == k)
                    && self.tag.as_ref().is_none_or(|t| a.meta.tags.contains(t))
                    && self.status.as_ref().is_none_or(|s| a.meta.status.eq_ignore_ascii_case(s))
                    && self.source.as_ref().is_none_or(|s| a.source().0 == *s)
                    && (!self.unused || self.index.uses_of(a).is_empty())
            })
            .collect()
    }

    fn sprite(&mut self, a: &Asset) -> Option<&Sprite> {
        let fresh = self.sprites.get(&a.path).is_some_and(|(m, _)| *m == a.modified);
        if !fresh {
            let s = Sprite::load(&a.path).ok()?;
            self.sprites.insert(a.path.clone(), (a.modified, s));
        }
        self.sprites.get(&a.path).map(|(_, s)| s)
    }

    /// The texture of one frame of an asset (frame 0 for tilesets and maps), cached until the file changes.
    fn thumb(&mut self, ctx: &egui::Context, dir: &Path, a: &Asset, frame: usize) -> Option<(TextureHandle, [usize; 2])> {
        let key = (a.path.clone(), frame);
        if let Some(t) = self.thumbs.get(&key).filter(|t| t.modified == a.modified) {
            return Some((t.tex.clone(), t.size));
        }
        let img = match a.kind {
            AssetKind::Map => {
                let m = Tilemap::load(&a.path).ok()?;
                let ts = Sprite::load(&pixelforge_core::workspace::sprite_path(dir, &m.tileset)).ok()?;
                shrink(render_map(&m, &ts, &RenderOptions::default()), THUMB_MAX)
            }
            _ => {
                let s = self.sprite(a)?;
                shrink(composite(s, frame.min(s.frame_count() - 1), None), THUMB_MAX)
            }
        };
        let size = [img.width, img.height];
        let tex = ctx.load_texture(format!("asset:{}:{frame}", a.path.display()), to_color_image(&img), TextureOptions::NEAREST);
        self.thumbs.insert(key, Thumb { modified: a.modified, tex: tex.clone(), size });
        Some((tex, size))
    }

    /// The frame to show now for an animated sprite under the pointer (or selected).
    fn frame_now(&mut self, a: &Asset, now: f64) -> usize {
        if a.kind != AssetKind::Sprite || a.frames < 2 {
            return 0;
        }
        let Some(s) = self.sprite(a) else { return 0 };
        let total: u32 = s.durations.iter().sum::<u32>().max(1);
        let mut t = ((now * 1000.0) as u64 % total as u64) as u32;
        for (i, d) in s.durations.iter().enumerate() {
            if t < *d {
                return i;
            }
            t -= d;
        }
        0
    }

    fn draw_image(ui: &egui::Ui, rect: egui::Rect, tex: &TextureHandle, size: [usize; 2], checker: &TextureHandle) {
        let p = ui.painter();
        let scale = (rect.width() / size[0] as f32).min(rect.height() / size[1] as f32);
        // Whole steps keep pixels square; below 2x a fractional step is better than a tiny image.
        let scale = if scale >= 2.0 { scale.floor() } else { scale };
        let img = egui::Rect::from_center_size(rect.center(), egui::vec2(size[0] as f32, size[1] as f32) * scale);
        let tiles = img.size() / 8.0;
        p.image(checker.id(), img, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(tiles.x / 2.0, tiles.y / 2.0)), Color32::from_gray(90));
        p.image(tex.id(), img, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
    }

    fn combo(ui: &mut egui::Ui, id: &str, all: &str, value: &mut Option<String>, options: &[(String, String)]) {
        let shown = value.as_ref().and_then(|v| options.iter().find(|(o, _)| o == v)).map_or(all.to_string(), |(_, l)| l.clone());
        egui::ComboBox::from_id_salt(id).selected_text(shown).show_ui(ui, |ui| {
            ui.selectable_value(value, None, all);
            for (v, l) in options {
                ui.selectable_value(value, Some(v.clone()), l);
            }
        });
    }

    /// The grid, with its filter bar. Returns what the user asked for.
    pub fn grid(&mut self, ui: &mut egui::Ui, dir: &Path, checker: &TextureHandle) -> Option<Action> {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        let mut action = None;
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search names, tags, sources").desired_width(200.0));
            let kinds = [(None, "All kinds"), (Some(AssetKind::Sprite), "Sprites"), (Some(AssetKind::Tileset), "Tilesets"), (Some(AssetKind::Map), "Maps")];
            egui::ComboBox::from_id_salt("asset-kind").selected_text(kinds.iter().find(|(k, _)| *k == self.kind).map_or("", |(_, l)| l)).show_ui(ui, |ui| {
                for (k, l) in kinds {
                    ui.selectable_value(&mut self.kind, k, l);
                }
            });
            let tags: Vec<(String, String)> = self.index.tags().into_iter().map(|t| (t.clone(), format!("#{t}"))).collect();
            Self::combo(ui, "asset-tag", "Any tag", &mut self.tag, &tags);
            let mut statuses: Vec<(String, String)> = STATUSES.iter().map(|s| (s.to_string(), s.to_string())).collect();
            statuses.push((String::new(), "No status".into()));
            Self::combo(ui, "asset-status", "Any status", &mut self.status, &statuses);
            let sources: Vec<(String, String)> = self.index.sources().into_iter().map(|s| (s.clone(), s)).collect();
            Self::combo(ui, "asset-source", "Any source", &mut self.source, &sources);
            ui.checkbox(&mut self.unused, "Not used by maps").on_hover_text("The game itself may still use these (like the hero)");
        });
        let visible: Vec<Asset> = self.visible().into_iter().cloned().collect();
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{} of {} assets", visible.len(), self.index.assets.len())).weak());
            let n = self.index.problems.len();
            if n > 0 {
                let label = RichText::new(format!("{n} broken reference{}", if n == 1 { "" } else { "s" })).color(Color32::from_rgb(255, 140, 90));
                if ui.link(label).clicked() {
                    self.show_problems = !self.show_problems;
                }
            }
        });
        if self.show_problems {
            for p in &self.index.problems {
                ui.label(RichText::new(format!("map {}: {}", p.map, p.message)).small().color(Color32::from_rgb(255, 170, 120)));
            }
        }
        ui.separator();
        let mut hovered = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                for a in &visible {
                    let selected = self.selected.as_ref().is_some_and(|(k, n)| *k == a.kind && *n == a.name);
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(CELL, CELL + 30.0), egui::Sense::click());
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let live = resp.hovered() || selected;
                    if resp.hovered() {
                        hovered = Some(a.path.clone());
                    }
                    let frame = if live { self.frame_now(a, now) } else { 0 };
                    if live && a.frames > 1 && a.kind == AssetKind::Sprite {
                        ctx.request_repaint_after(std::time::Duration::from_millis(30));
                    }
                    let p = ui.painter().clone();
                    p.rect_filled(rect, 4.0, if resp.hovered() { Color32::from_gray(40) } else { Color32::from_gray(28) });
                    let img_rect = egui::Rect::from_min_size(rect.min, egui::vec2(CELL, CELL)).shrink(6.0);
                    match self.thumb(&ctx, dir, a, frame) {
                        Some((tex, size)) => Self::draw_image(ui, img_rect, &tex, size, checker),
                        None => {
                            p.text(img_rect.center(), egui::Align2::CENTER_CENTER, "can't read", egui::FontId::proportional(11.0), Color32::from_rgb(255, 120, 100));
                        }
                    }
                    let name_pos = egui::pos2(rect.min.x + 6.0, rect.min.y + CELL);
                    p.text(name_pos, egui::Align2::LEFT_TOP, &a.name, egui::FontId::proportional(13.0), Color32::from_gray(225));
                    let mut sub = a.kind.label().to_string();
                    if !a.meta.status.is_empty() {
                        sub = format!("{sub} · {}", a.meta.status);
                    }
                    p.text(name_pos + egui::vec2(0.0, 15.0), egui::Align2::LEFT_TOP, sub, egui::FontId::proportional(11.0), Color32::from_gray(140));
                    let (sw, col) = if selected { (2.0, Color32::from_rgb(255, 214, 0)) } else { (1.0, Color32::from_gray(55)) };
                    p.rect_stroke(rect, 4.0, Stroke::new(sw, col), egui::StrokeKind::Inside);
                    let label = format!("{} {}", a.kind.label(), a.name);
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &label));
                    if resp.double_clicked() {
                        action = Some(Action::Open(a.entry()));
                    } else if resp.clicked() {
                        self.select(a);
                    }
                }
            });
            if visible.is_empty() {
                ui.label("No assets match.");
            }
        });
        if hovered != self.hovered {
            self.hovered = hovered;
            ctx.request_repaint();
        }
        action
    }

    pub fn select(&mut self, a: &Asset) {
        self.selected = Some((a.kind, a.name.clone()));
        self.rename_buf = a.name.clone();
        self.confirm_delete = false;
    }

    /// Write metadata; a failure is reported through `out` (success leaves it alone).
    fn set_meta(&mut self, dir: &Path, a: &Asset, out: &mut Option<Action>, f: impl FnOnce(&mut assets::Meta)) {
        match assets::update_meta(dir, a.kind, &a.name, f) {
            Ok(meta) => {
                // Show it now; the next refresh re-reads the file anyway.
                if let Some(x) = self.index.assets.iter_mut().find(|x| x.kind == a.kind && x.name == a.name) {
                    x.meta = meta;
                }
            }
            Err(e) => *out = Some(Action::Status(format!("Couldn't save {}: {e}", a.name))),
        }
    }

    /// A generated asset's other candidates (pro images come as a set): click one to use it.
    fn candidate_picker(&mut self, ui: &mut egui::Ui, dir: &Path, a: &Asset, locked: bool, action: &mut Option<Action>) {
        let list = pixelforge_gen::candidates(dir, &a.name);
        if list.is_empty() {
            return;
        }
        let picked = self.sprite(a).and_then(pixelforge_core::generate::Provenance::of).and_then(|p| p.ids["picked"].as_u64()).map(|i| i as usize);
        egui::CollapsingHeader::new(format!("Candidates ({})", list.len())).id_salt(("candidates", &a.name)).default_open(true).show(ui, |ui| {
            ui.label(RichText::new("PixelLab made these as one set. Click one to use it instead (free).").small().weak());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(3.0, 3.0);
                for (i, path) in list.iter().enumerate() {
                    let key = (path.clone(), crate::modified(path));
                    let tex = match self.candidates.get(&key) {
                        Some(t) => t.clone(),
                        None => {
                            let Ok(d) = std::fs::read(path).map_err(|e| e.to_string()).and_then(|b| pixelforge_render::decode::decode(&b).map_err(|e| e.to_string())) else { continue };
                            let t = ui.ctx().load_texture(format!("cand:{}", path.display()), to_color_image(&d.image), TextureOptions::NEAREST);
                            self.candidates.insert(key, t.clone());
                            t
                        }
                    };
                    let size = tex.resolution_vec2();
                    let k = (40.0 / size.x.max(size.y)).max(1.0).floor();
                    let mut b = egui::Button::image(egui::Image::new(&tex).fit_to_exact_size(size * k)).fill(Color32::from_gray(40));
                    if Some(i) == picked {
                        b = b.stroke(Stroke::new(2.0, Color32::from_rgb(255, 190, 90)));
                    }
                    let r = ui.add_enabled(!locked, b);
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !locked, format!("candidate {i}")));
                    let r = r.on_hover_text(if Some(i) == picked { format!("Candidate {i} (in use)") } else { format!("Use candidate {i}") });
                    if r.clicked() && Some(i) != picked {
                        *action = Some(match pixelforge_gen::pick(dir, &a.name, i) {
                            Ok(rep) => Action::Changed {
                                gone: a.path.clone(),
                                message: format!("{} now uses candidate {i}{}", a.name, if rep.checks.is_empty() { String::new() } else { format!(". Check: {}", rep.checks.join("; ")) }),
                            },
                            Err(e) => Action::Status(format!("Couldn't use candidate {i}: {e}")),
                        });
                    }
                }
            });
        });
    }

    /// The selected asset's details, for the inspector. `busy` = the open document has unsaved
    /// edits, so files must not change under it.
    pub fn details(&mut self, ui: &mut egui::Ui, dir: &Path, checker: &TextureHandle, busy: Option<&Path>) -> Option<Action> {
        // Same width whatever is selected, so the panel doesn't jump.
        ui.set_min_width(250.0);
        let Some(a) = self.selected_asset().cloned() else {
            ui.label("Click an asset to see its details. Double-click opens it.");
            return None;
        };
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        let mut action = None;
        ui.heading(&a.name);
        let size = match a.kind {
            AssetKind::Map => format!("map, {} × {} cells, tileset {}", a.size.0, a.size.1, a.tileset),
            AssetKind::Tileset => format!("tileset, {} tiles, {} colours", a.tiles, a.colors),
            AssetKind::Sprite => format!("sprite, {} × {} px, {} frame{}, {} colours", a.size.0, a.size.1, a.frames, if a.frames == 1 { "" } else { "s" }, a.colors),
        };
        ui.label(size);
        if !a.animations.is_empty() {
            ui.label(RichText::new(format!("Animations: {}", a.animations.join(", "))).small());
        }
        let frame = self.frame_now(&a, now);
        if let Some((tex, sz)) = self.thumb(&ctx, dir, &a, frame) {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width().min(260.0), 160.0), egui::Sense::hover());
            ui.painter().rect_filled(rect, 4.0, Color32::from_gray(22));
            Self::draw_image(ui, rect.shrink(4.0), &tex, sz, checker);
        }
        ui.horizontal(|ui| {
            if ui.button("Open").clicked() {
                action = Some(Action::Open(a.entry()));
            }
            if a.reference {
                ui.label(RichText::new("reference: not exported").small().weak());
            }
            if let Some(r) = &a.generated
                && ui.button("Regenerate…").on_hover_text("Open Generate with the same settings, to make a new version or a variation").clicked()
            {
                action = Some(Action::Generate { request: Some(r.clone()), animate: None });
            }
            if a.kind == AssetKind::Sprite && ui.button("Animate…").on_hover_text("Generate an animation from this sprite with PixelLab").clicked() {
                action = Some(Action::Generate { request: None, animate: Some(a.name.clone()) });
            }
        });
        let locked = busy == Some(a.path.as_path());
        if a.kind == AssetKind::Sprite && a.generated.is_some() {
            self.candidate_picker(ui, dir, &a, locked, &mut action);
        }
        ui.separator();

        if locked {
            ui.label(RichText::new("Unsaved edits to this asset are open: save or revert them to change its details.").small().color(Color32::from_rgb(255, 190, 90)));
        }
        ui.add_enabled_ui(!locked, |ui| {
            egui::Grid::new("asset-meta").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                ui.label("Status");
                let mut status = a.meta.status.clone();
                egui::ComboBox::from_id_salt("asset-set-status").selected_text(if status.is_empty() { "-" } else { status.as_str() }).show_ui(ui, |ui| {
                    ui.selectable_value(&mut status, String::new(), "-");
                    for s in STATUSES {
                        ui.selectable_value(&mut status, s.to_string(), s);
                    }
                });
                if status != a.meta.status {
                    self.set_meta(dir, &a, &mut action, |m| m.status = status);
                }
                ui.end_row();

                let (guess, guessed) = a.source();
                for (label, field, hint) in [("Source", 0, if guessed && !guess.is_empty() { format!("{guess} (guessed)") } else { "where it came from".into() }), ("Terms", 1, "license or terms of use".into())] {
                    ui.label(label);
                    let mut text = if field == 0 { a.meta.source.clone() } else { a.meta.terms.clone() };
                    let r = ui.add(egui::TextEdit::singleline(&mut text).hint_text(hint).desired_width(170.0));
                    if r.lost_focus() {
                        let old = if field == 0 { &a.meta.source } else { &a.meta.terms };
                        if text.trim() != old {
                            let t = text.trim().to_string();
                            self.set_meta(dir, &a, &mut action, |m| if field == 0 { m.source = t } else { m.terms = t });
                        }
                    } else if r.changed() {
                        // Keep typing in the index copy; written when focus leaves.
                        if let Some(x) = self.index.assets.iter_mut().find(|x| x.kind == a.kind && x.name == a.name) {
                            if field == 0 { x.meta.source = text } else { x.meta.terms = text }
                        }
                    }
                    ui.end_row();
                }
            });
            if guessed_source_unsaved(&a) && ui.small_button(format!("Set source to {}", a.source().0)).clicked() {
                let s = a.source().0;
                self.set_meta(dir, &a, &mut action, |m| m.source = s);
            }

            ui.add_space(4.0);
            ui.label("Tags");
            let mut remove = None;
            ui.horizontal_wrapped(|ui| {
                for t in &a.meta.tags {
                    if ui.small_button(format!("#{t}  x")).on_hover_text(format!("Remove tag {t}")).clicked() {
                        remove = Some(t.clone());
                    }
                }
            });
            if let Some(t) = remove {
                self.set_meta(dir, &a, &mut action, |m| {
                    m.remove_tag(&t);
                });
            }
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.tag_buf).hint_text("new tag").desired_width(120.0));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.button("Add tag").clicked() || enter) && !self.tag_buf.trim().is_empty() {
                    let t = std::mem::take(&mut self.tag_buf);
                    self.set_meta(dir, &a, &mut action, |m| {
                        for part in t.split(',') {
                            m.add_tag(part);
                        }
                    });
                }
            });
        });
        ui.separator();

        let uses = self.index.uses_of(&a).to_vec();
        ui.label(RichText::new("Used by").strong());
        if uses.is_empty() {
            ui.label(RichText::new(if a.kind == AssetKind::Map { "No door leads here" } else { "No map uses this (the game itself may)" }).small().weak());
        }
        for u in &uses {
            if ui.link(format!("{}: {}", u.map, u.what)).on_hover_text("Open the map").clicked()
                && let Some(m) = self.index.get(AssetKind::Map, &u.map)
            {
                action = Some(Action::Open(m.entry()));
            }
        }
        if let Some(src) = &a.pixelized_from {
            ui.label(RichText::new(format!("Pixelized from {src}")).small().weak());
        }
        if !a.notes.is_empty() {
            egui::CollapsingHeader::new("Notes").show(ui, |ui| ui.label(RichText::new(&a.notes).small()));
        }
        ui.separator();

        ui.add_enabled_ui(busy.is_none(), |ui| {
            if busy.is_some() {
                ui.label(RichText::new("Save or revert the open document to rename or delete.").small().weak());
            }
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.rename_buf).desired_width(140.0));
                let differs = self.rename_buf.trim() != a.name && !self.rename_buf.trim().is_empty();
                if ui.add_enabled(differs, egui::Button::new("Rename")).on_hover_text("Renames the file and updates every map that refers to it").clicked() {
                    let new = self.rename_buf.trim().to_string();
                    action = Some(match assets::rename(dir, a.kind, &a.name, &new) {
                        Ok(r) => {
                            self.selected = Some((a.kind, new.clone()));
                            let n: usize = r.maps.iter().map(|(_, n)| n).sum();
                            let maps: Vec<&str> = r.maps.iter().map(|(m, _)| m.as_str()).collect();
                            self.stamp.clear();
                            let message = format!("Renamed {} to {new}; {n} reference(s) updated{}", a.name, if maps.is_empty() { String::new() } else { format!(" in {}", maps.join(", ")) });
                            Action::Changed { gone: a.path.clone(), message }
                        }
                        Err(e) => Action::Status(format!("Couldn't rename: {e}")),
                    });
                }
            });
            if !self.confirm_delete {
                if ui.button("Delete…").clicked() {
                    self.confirm_delete = true;
                }
            } else {
                let warn = if uses.is_empty() {
                    format!("Move {} to the workspace's .trash folder?", a.name)
                } else {
                    format!("{} is used {} time(s); those maps will have broken references. Move it to .trash anyway?", a.name, uses.len())
                };
                ui.label(RichText::new(warn).color(Color32::from_rgb(255, 170, 120)));
                ui.horizontal(|ui| {
                    if ui.button("Move to trash").clicked() {
                        action = Some(match assets::delete(dir, a.kind, &a.name, true) {
                            Ok(to) => {
                                self.selected = None;
                                self.stamp.clear();
                                Action::Changed { gone: a.path.clone(), message: format!("Moved {} to {}", a.name, to.display()) }
                            }
                            Err(e) => Action::Status(format!("Couldn't delete: {e}")),
                        });
                        self.confirm_delete = false;
                    }
                    if ui.button("Cancel").clicked() {
                        self.confirm_delete = false;
                    }
                });
            }
        });
        action
    }
}

fn guessed_source_unsaved(a: &Asset) -> bool {
    let (s, guessed) = a.source();
    guessed && !s.is_empty()
}
