//! Map editing in the app: tools, strokes, undo/redo, the brush palette, layers and markers.
//! The rules (which layer, terrain edges, wall joins) live in `pixelforge_core::mapedit`.

use eframe::egui::{self, Color32, Pos2, Rect, RichText, Stroke, TextureHandle, TextureOptions, pos2};
use pixelforge_core::autotile::ensure_layer;
use pixelforge_core::mapedit::{self, Brush, TileGroups};
use pixelforge_core::markers::{cell_px, marker_color};
use pixelforge_core::{Orientation, Result, Sprite, Tilemap};
use pixelforge_render::map::IsoGeom;
use serde_json::Value;

use crate::canvas::{Ghost, Label, Overlay, Shape};

const UNDO_LIMIT: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapTool {
    Paint,
    Rect,
    Erase,
    Picker,
    Marker,
}

impl MapTool {
    pub const ALL: [MapTool; 5] = [MapTool::Paint, MapTool::Rect, MapTool::Erase, MapTool::Picker, MapTool::Marker];

    pub fn label(self) -> &'static str {
        match self {
            MapTool::Paint => "Paint",
            MapTool::Rect => "Box",
            MapTool::Erase => "Erase",
            MapTool::Picker => "Pick",
            MapTool::Marker => "Marker",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            MapTool::Paint => "B",
            MapTool::Rect => "U",
            MapTool::Erase => "E",
            MapTool::Picker => "I",
            MapTool::Marker => "M",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            MapTool::Paint => "Drag to paint with the brush. Right button removes what the brush would paint.",
            MapTool::Rect => "Drag a box to fill it. With a wall brush, builds a room.",
            MapTool::Erase => "Removes the top tile; a drag stays on the layer it started on.",
            MapTool::Picker => "Click a tile to make it the brush (or Alt+click with any tool).",
            MapTool::Marker => "Click places a point, drag a box. Click a marker to select it; Delete removes it.",
        }
    }
}

struct MapStroke {
    marker: bool,
    erase: bool,
    /// Layers this stroke changes. An eraser stroke fills this on its first non-empty cell.
    layers: Vec<usize>,
    rect: bool,
    start: (i64, i64),
    last: (i64, i64),
    moved: bool,
}

pub struct MapEditor {
    pub tool: MapTool,
    pub brush: Brush,
    /// Pick the layer from the brush (ground, a terrain's layer, walls, decorations).
    pub auto_layer: bool,
    /// The layer to paint on when `auto_layer` is off (and the last one painted).
    pub layer: usize,
    pub groups: TileGroups,
    pub unsaved: bool,
    undo: Vec<Tilemap>,
    redo: Vec<Tilemap>,
    stroke: Option<MapStroke>,
    /// Type given to new markers.
    pub marker_type: String,
    /// Index into the map's markers.
    pub selected: Option<usize>,
    /// The marker whose form edits are being merged into one undo step.
    marker_edit: Option<usize>,
    props_buf: String,
    props_err: Option<String>,
    /// The cell under the pointer last frame, for the cursor outline and brush preview.
    pub hover: Option<(i64, i64)>,
    sheet: Option<TextureHandle>,
}

fn default_brush(ts: &Sprite, g: &TileGroups) -> Brush {
    match ts.terrains.first() {
        Some(t) => Brush::Terrain(t.name.clone()),
        None => Brush::Tile(g.ground.first().copied().unwrap_or(0)),
    }
}

fn brush_valid(ts: &Sprite, b: &Brush) -> bool {
    match b {
        Brush::Remove(_) => true,
        _ => mapedit::brush_tile(ts, b).is_some_and(|t| t >= 0 && (t as usize) < ts.tile_count()),
    }
}

impl MapEditor {
    pub fn new(ts: &Sprite) -> MapEditor {
        let groups = mapedit::classify(ts);
        MapEditor {
            tool: MapTool::Paint,
            brush: default_brush(ts, &groups),
            auto_layer: true,
            layer: 0,
            groups,
            unsaved: false,
            undo: vec![],
            redo: vec![],
            stroke: None,
            marker_type: "spawn".into(),
            selected: None,
            marker_edit: None,
            props_buf: String::new(),
            props_err: None,
            hover: None,
            sheet: None,
        }
    }

    /// Keep the tool and brush when the same map reloads from disk.
    pub fn keep_tools(&mut self, old: &MapEditor, ts: &Sprite) {
        self.tool = old.tool;
        self.auto_layer = old.auto_layer;
        self.layer = old.layer;
        self.marker_type = old.marker_type.clone();
        if brush_valid(ts, &old.brush) {
            self.brush = old.brush.clone();
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn stroking(&self) -> bool {
        self.stroke.is_some()
    }

    pub fn checkpoint(&mut self, m: &Tilemap) {
        self.undo.push(m.clone());
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.unsaved = true;
        self.marker_edit = None;
    }

    pub fn undo(&mut self, m: &mut Tilemap) -> bool {
        let Some(prev) = self.undo.pop() else { return false };
        self.redo.push(std::mem::replace(m, prev));
        self.after_history(m);
        true
    }

    pub fn redo(&mut self, m: &mut Tilemap) -> bool {
        let Some(next) = self.redo.pop() else { return false };
        self.undo.push(std::mem::replace(m, next));
        self.after_history(m);
        true
    }

    fn after_history(&mut self, m: &Tilemap) {
        self.unsaved = true;
        self.stroke = None;
        self.marker_edit = None;
        if self.selected.is_some_and(|i| i >= m.markers.len()) {
            self.selected = None;
        }
        self.load_props(m);
    }

    fn load_props(&mut self, m: &Tilemap) {
        self.props_buf = self
            .selected
            .and_then(|i| m.markers[i]["props"].as_object())
            .map(mapedit::props_text)
            .unwrap_or_default();
        self.props_err = None;
    }

    fn select(&mut self, m: &Tilemap, i: Option<usize>) {
        self.selected = i;
        self.marker_edit = None;
        self.load_props(m);
    }

    /// Whether the brush paints a roof (so a "hide roofs" view should turn off).
    pub fn paints_roof(&self, ts: &Sprite) -> bool {
        matches!(&self.brush, Brush::Terrain(n) if ts.terrains.iter().any(|t| &t.name == n && pixelforge_core::autotile::is_roof(t)))
    }

    /// The layer the brush paints on now.
    pub fn target_layer(&self, m: &Tilemap, ts: &Sprite, level: usize) -> String {
        if self.auto_layer {
            mapedit::layer_for(ts, &self.groups, &self.brush)
        } else {
            m.level_layers(level).get(self.layer).map_or(String::new(), |l| l.name.clone())
        }
    }

    /// Mouse down at a cell (may be off the map) and cell-grid point. Returns whether the map changed.
    pub fn begin(&mut self, m: &mut Tilemap, ts: &Sprite, level: usize, cell: (i64, i64), secondary: bool, alt: bool) -> Result<bool> {
        let tool = if alt { MapTool::Picker } else { self.tool };
        let inside = cell.0 >= 0 && cell.1 >= 0 && (cell.0 as usize) < m.cols && (cell.1 as usize) < m.rows;
        let new = |marker, erase, layers, rect| MapStroke { marker, erase, layers, rect, start: cell, last: cell, moved: false };
        match tool {
            MapTool::Marker => {
                if !secondary {
                    self.stroke = Some(new(true, false, vec![], false));
                }
                return Ok(false);
            }
            MapTool::Picker => {
                if inside && let Some(b) = mapedit::pick(m, ts, level, cell.0 as usize, cell.1 as usize) {
                    self.brush = b;
                    self.tool = MapTool::Paint;
                }
                return Ok(false);
            }
            _ => {}
        }
        let removing = matches!(self.brush, Brush::Remove(_));
        let erase = secondary || tool == MapTool::Erase || removing;
        self.checkpoint(m);
        let layers = if !erase {
            if self.auto_layer {
                vec![ensure_layer(m, ts, &mapedit::layer_for(ts, &self.groups, &self.brush), level)?]
            } else {
                vec![self.layer]
            }
        } else if !self.auto_layer {
            vec![self.layer]
        } else if tool == MapTool::Erase {
            vec![] // locks onto the first tile it erases
        } else {
            let names = match &self.brush {
                Brush::Remove(ls) => ls.clone(),
                b => vec![mapedit::layer_for(ts, &self.groups, b)],
            };
            let lis: Vec<usize> = names.iter().filter_map(|n| mapedit::layer_index(m, level, n)).collect();
            if lis.is_empty() {
                self.undo.pop(); // nothing of that kind here
                return Ok(false);
            }
            lis
        };
        if let [li] = layers[..] {
            self.layer = li;
        }
        let rect = tool == MapTool::Rect;
        self.stroke = Some(new(false, erase, layers, rect));
        if rect {
            return Ok(false);
        }
        self.apply(m, ts, level, &[cell])
    }

    fn apply(&mut self, m: &mut Tilemap, ts: &Sprite, level: usize, cells: &[(i64, i64)]) -> Result<bool> {
        let Some(st) = &mut self.stroke else { return Ok(false) };
        if st.erase {
            if st.layers.is_empty() {
                let layers = m.level_layers(level);
                let first = cells.iter().find_map(|&(x, y)| {
                    let ok = x >= 0 && y >= 0 && (x as usize) < m.cols && (y as usize) < m.rows;
                    ok.then(|| mapedit::top_layer_at(layers, m.cols, x as usize, y as usize)).flatten()
                });
                let Some(li) = first else { return Ok(false) };
                st.layers = vec![li];
                self.layer = li;
            }
            mapedit::erase(m, ts, level, &st.layers, cells)?;
        } else {
            mapedit::paint(m, ts, level, st.layers[0], &self.brush, cells)?;
        }
        Ok(true)
    }

    pub fn drag(&mut self, m: &mut Tilemap, ts: &Sprite, level: usize, cell: (i64, i64)) -> Result<bool> {
        let Some(st) = &mut self.stroke else { return Ok(false) };
        if cell == st.last {
            return Ok(false);
        }
        st.moved |= cell != st.start;
        let from = std::mem::replace(&mut st.last, cell);
        if st.marker || st.rect {
            return Ok(false);
        }
        self.apply(m, ts, level, &mapedit::line_cells(from, cell))
    }

    /// Mouse up. `grid` is the cell-grid point under the pointer (for selecting markers).
    pub fn end(&mut self, m: &mut Tilemap, ts: &Sprite, level: usize, grid: Option<(f64, f64)>) -> Result<bool> {
        let Some(st) = self.stroke.take() else { return Ok(false) };
        let (a, b) = (st.start, st.last);
        if st.marker {
            if !st.moved
                && let Some((gx, gy)) = grid
                && let Some(i) = mapedit::marker_at(m, level, gx, gy)
            {
                self.select(m, Some(i));
                return Ok(false);
            }
            let k = if st.moved {
                let clamp = |v: i64, n: usize| v.clamp(0, n as i64 - 1);
                let (x0, y0) = (clamp(a.0.min(b.0), m.cols), clamp(a.1.min(b.1), m.rows));
                let (x1, y1) = (clamp(a.0.max(b.0), m.cols), clamp(a.1.max(b.1), m.rows));
                mapedit::new_marker(m, &self.marker_type, "rect", level, x0 as f64, y0 as f64, (x1 - x0 + 1) as f64, (y1 - y0 + 1) as f64)
            } else {
                mapedit::new_marker(m, &self.marker_type, "point", level, a.0 as f64 + 0.5, a.1 as f64 + 0.5, 0.0, 0.0)
            };
            let Ok(k) = k else { return Ok(false) }; // clicked off the map
            self.checkpoint(m);
            m.markers.push(k);
            self.select(m, Some(m.markers.len() - 1));
            return Ok(true);
        }
        if !st.rect {
            return Ok(false);
        }
        if let Brush::Wall { set, kind, .. } = &self.brush
            && !st.erase
        {
            mapedit::build_room(m, ts, level, set, kind, a.0, a.1, b.0, b.1)?;
            return Ok(true);
        }
        self.stroke = Some(st);
        let changed = self.apply(m, ts, level, &mapedit::rect_cells(a, b));
        self.stroke = None;
        changed
    }

    pub fn delete_marker(&mut self, m: &mut Tilemap, i: usize) {
        if i < m.markers.len() {
            self.checkpoint(m);
            m.markers.remove(i);
            let sel = match self.selected {
                Some(s) if s == i => None,
                Some(s) if s > i => Some(s - 1),
                s => s,
            };
            self.select(m, sel);
        }
    }

    /// Start of a marker form edit: one undo step per marker however many keystrokes.
    fn edit_marker(&mut self, m: &Tilemap, i: usize) {
        if self.marker_edit != Some(i) {
            self.checkpoint(m);
            self.marker_edit = Some(i);
        }
        self.unsaved = true;
    }

    fn sheet(&mut self, ctx: &egui::Context, ts: &Sprite) -> TextureHandle {
        self.sheet
            .get_or_insert_with(|| {
                let img = pixelforge_render::composite(ts, 0, None);
                ctx.load_texture("tileset", egui::ColorImage::from_rgba_unmultiplied([img.width, img.height], &img.data), TextureOptions::NEAREST)
            })
            .clone()
    }

    /// Canvas overlay: the cursor cell, the box being dragged, the brush preview and markers.
    pub fn overlay(&mut self, ctx: &egui::Context, m: &Tilemap, ts: &Sprite, level: usize) -> Overlay {
        let mut o = Overlay::default();
        let px = |gx: f64, gy: f64| {
            let (x, y) = cell_px(m, ts, gx, gy, level);
            pos2(x as f32, y as f32)
        };
        let quad = |x0: f64, y0: f64, x1: f64, y1: f64| vec![px(x0, y0), px(x1, y0), px(x1, y1), px(x0, y1)];
        let inside = |(x, y): (i64, i64)| x >= 0 && y >= 0 && (x as usize) < m.cols && (y as usize) < m.rows;
        // Brush preview, under the outlines.
        let painting = matches!(self.tool, MapTool::Paint | MapTool::Rect) && self.stroke.is_none();
        if painting
            && let Some(c) = self.hover.filter(|&c| inside(c))
            && let Some(t) = mapedit::brush_tile(ts, &self.brush)
            && let (Some((tw, th, _, _)), Some((ox, oy))) = (ts.tile_grid(), ts.tile_origin(t.max(0) as usize))
        {
            let tex = self.sheet(ctx, ts);
            let (x, y) = match IsoGeom::new(m, ts).filter(|_| m.orientation == Orientation::Isometric) {
                Some(g) => g.cell_xy(c.0 as usize, c.1 as usize, level),
                None => (c.0 * tw as i64, c.1 * th as i64),
            };
            let (w, h) = (ts.width as f32, ts.height as f32);
            o.ghost = Some(Ghost {
                tex: tex.id(),
                uv: Rect::from_min_max(pos2(ox as f32 / w, oy as f32 / h), pos2((ox + tw) as f32 / w, (oy + th) as f32 / h)),
                rect: Rect::from_min_size(pos2(x as f32, y as f32), egui::vec2(tw as f32, th as f32)),
            });
        }
        let white = Stroke::new(1.5, Color32::from_white_alpha(200));
        if let Some(st) = &self.stroke
            && (st.rect || (st.marker && st.moved))
        {
            let (a, b) = (st.start, st.last);
            let (x0, y0, x1, y1) = (a.0.min(b.0) as f64, a.1.min(b.1) as f64, (a.0.max(b.0) + 1) as f64, (a.1.max(b.1) + 1) as f64);
            let fill = if st.erase { Color32::from_rgba_unmultiplied(255, 80, 100, 50) } else { Color32::from_white_alpha(30) };
            o.shapes.push(Shape { points: quad(x0, y0, x1, y1), closed: true, fill, stroke: white });
        } else if let Some(c) = self.hover.filter(|&c| inside(c)) {
            let (x, y) = (c.0 as f64, c.1 as f64);
            o.shapes.push(Shape { points: quad(x, y, x + 1.0, y + 1.0), closed: true, fill: Color32::TRANSPARENT, stroke: white });
        }
        for (i, k) in m.markers.iter().enumerate() {
            if mapedit::marker_level(k) != level {
                continue;
            }
            let [r, g, b] = marker_color(k["type"].as_str().unwrap_or(""));
            let color = Color32::from_rgb(r, g, b);
            let on = self.selected == Some(i);
            let stroke = Stroke::new(if on { 3.0 } else { 2.0 }, if on { Color32::WHITE } else { color });
            let fill = Color32::from_rgba_unmultiplied(r, g, b, if on { 110 } else { 60 });
            let f = |key: &str| k[key].as_f64().unwrap_or(0.0);
            let (x, y) = (f("x"), f("y"));
            let (points, closed, at) = match k["shape"].as_str() {
                Some("rect") => (quad(x, y, x + f("w"), y + f("h")), true, px(x + f("w") / 2.0, y + f("h") / 2.0)),
                Some("path") => {
                    let pts: Vec<Pos2> = k["points"]
                        .as_array()
                        .map(|ps| ps.iter().map(|p| px(p[0].as_f64().unwrap_or(0.0), p[1].as_f64().unwrap_or(0.0))).collect())
                        .unwrap_or_default();
                    let at = pts.first().copied().unwrap_or(px(x, y));
                    (pts, false, at)
                }
                _ => {
                    let ring = (0..16)
                        .map(|j| {
                            let a = j as f64 / 16.0 * std::f64::consts::TAU;
                            px(x + 0.3 * a.cos(), y + 0.3 * a.sin())
                        })
                        .collect();
                    (ring, true, px(x, y))
                }
            };
            o.shapes.push(Shape { points, closed, fill, stroke });
            let name = k["name"].as_str().unwrap_or("").to_string();
            let lift = (cell_px(m, ts, 0.0, 1.0, level).1 - cell_px(m, ts, 0.0, 0.0, level).1) as f32 * 0.6;
            o.labels.push(Label { at: at - egui::vec2(0.0, lift), text: name, color: Color32::WHITE });
        }
        o
    }
}

/// A clickable tile thumbnail. Returns its response.
pub(crate) fn thumb(ui: &mut egui::Ui, tex: &TextureHandle, ts: &Sprite, tile: Option<i32>, on: bool, tip: &str) -> egui::Response {
    let (tw, th) = ts.tile_grid().map_or((16, 16), |g| (g.0, g.1));
    let h = 40.0;
    let w = (h * tw as f32 / th as f32).clamp(24.0, 48.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::click());
    let p = ui.painter();
    p.rect_filled(rect, 3.0, Color32::from_gray(22));
    match tile.and_then(|t| ts.tile_origin(t.max(0) as usize)) {
        Some((ox, oy)) => {
            let (sw, sh) = (ts.width as f32, ts.height as f32);
            let uv = Rect::from_min_max(pos2(ox as f32 / sw, oy as f32 / sh), pos2((ox + tw) as f32 / sw, (oy + th) as f32 / sh));
            let scale = (rect.width() / tw as f32).min(rect.height() / th as f32);
            let img = Rect::from_center_size(rect.center(), egui::vec2(tw as f32, th as f32) * scale);
            p.image(tex.id(), img, uv, Color32::WHITE);
        }
        None => {
            // The "Remove" brush: a red cross.
            let s = Stroke::new(2.0, Color32::from_rgb(255, 92, 122));
            let r = rect.shrink(12.0);
            p.line_segment([r.left_top(), r.right_bottom()], s);
            p.line_segment([r.right_top(), r.left_bottom()], s);
        }
    }
    let (sw, col) = if on { (2.0, Color32::from_rgb(255, 214, 0)) } else { (1.0, Color32::from_gray(60)) };
    p.rect_stroke(rect, 3.0, Stroke::new(sw, col), egui::StrokeKind::Inside);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, tip));
    resp.on_hover_text(tip)
}

/// One group of brushes; returns the one clicked.
fn brush_group(ui: &mut egui::Ui, tex: &TextureHandle, ts: &Sprite, current: &Brush, items: &[(Brush, Option<i32>, String)]) -> Option<Brush> {
    let mut pick = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(3.0, 3.0);
        for (b, tile, tip) in items {
            if thumb(ui, tex, ts, *tile, b == current, tip).clicked() {
                pick = Some(b.clone());
            }
        }
    });
    pick
}

/// The map inspector below the view toggles: tools, brushes, layers, markers. Returns whether
/// the map changed.
pub fn map_tools(ui: &mut egui::Ui, m: &mut Tilemap, ts: &Sprite, level: &mut usize, ed: &mut MapEditor) -> bool {
    let mut changed = false;
    let iso = m.orientation == Orientation::Isometric;
    ui.label(RichText::new("Tools").strong());
    ui.horizontal_wrapped(|ui| {
        for t in MapTool::ALL {
            ui.selectable_value(&mut ed.tool, t, t.label()).on_hover_text(format!("{} ({})", t.label(), t.key()));
        }
    });
    ui.label(RichText::new(ed.tool.hint()).small().weak());
    ui.label(RichText::new("Space+drag or middle-drag pans.").small().weak());
    ui.separator();

    if iso {
        ui.label(RichText::new("Level").strong());
        ui.horizontal_wrapped(|ui| {
            for lv in 0..m.level_count() {
                changed |= ui.selectable_value(level, lv, format!("Level {lv}")).changed();
            }
            if ui.small_button("+ Add level").on_hover_text("A new floor on top (PgUp/PgDn switch levels)").clicked() {
                ed.checkpoint(m);
                if let Ok(lv) = mapedit::add_level(m) {
                    *level = lv;
                    changed = true;
                }
            }
        });
        ui.label(RichText::new("You edit the level shown; levels above it are hidden.").small().weak());
        ui.separator();
    }

    if ed.tool != MapTool::Marker {
        let tex = ed.sheet(ui.ctx(), ts);
        ui.label(RichText::new("Brush").strong());
        ui.label(RichText::new(format!("{}, on layer \"{}\"", ed.brush.label(), ed.target_layer(m, ts, *level))).small());
        let mut pick = None;
        let current = ed.brush.clone();
        ui.label(RichText::new("Terrains: edges and corners are picked for you").small().weak());
        let terrains: Vec<_> = ts.terrains.iter().map(|t| (Brush::Terrain(t.name.clone()), t.source.first().copied(), format!("{} terrain", t.name))).collect();
        if terrains.is_empty() {
            ui.label(RichText::new("None yet (generate an autotile in the tileset)").small().weak());
        }
        pick = pick.or(brush_group(ui, &tex, ts, &current, &terrains));
        let tile = |t: &i32| (Brush::Tile(*t), Some(*t), format!("tile #{t}"));
        ui.label(RichText::new(if iso { "Floors" } else { "Ground" }).small().weak());
        let ground: Vec<_> = ed.groups.ground.iter().map(tile).collect();
        pick = pick.or(brush_group(ui, &tex, ts, &current, &ground));
        if iso && (!ts.wall_sets.is_empty() || !ed.groups.walls.is_empty()) {
            ui.label(RichText::new("Walls join up by themselves. With Box, a wall brush builds a room.").small().weak());
            let mut walls = vec![(Brush::Remove(vec!["west_wall".into(), "north_wall".into()]), None, "Remove walls".to_string())];
            for ws in &ts.wall_sets {
                for kind in ["straight", "door", "window", "low"] {
                    for side in ["west", "north"] {
                        let b = Brush::Wall { set: ws.name.clone(), side: side.into(), kind: kind.into() };
                        let name = match kind {
                            "straight" => "wall",
                            "low" => "parapet",
                            k => k,
                        };
                        walls.push((b, mapedit::wall_tile(ts, &ws.name, side, kind), format!("{} {side} {name}", ws.name)));
                    }
                }
            }
            walls.extend(ed.groups.walls.iter().map(tile));
            pick = pick.or(brush_group(ui, &tex, ts, &current, &walls));
        }
        let deco_layer = if iso { "object" } else { "deco" };
        ui.label(RichText::new(if iso { "Objects" } else { "Decorations" }).small().weak());
        let mut deco = vec![(Brush::Remove(vec![deco_layer.into()]), None, format!("Remove {deco_layer}s"))];
        deco.extend(ed.groups.deco.iter().map(tile));
        pick = pick.or(brush_group(ui, &tex, ts, &current, &deco));
        let from_sheet = egui::CollapsingHeader::new("All tiles").id_salt("all_tiles").show(ui, |ui| {
            ui.label(RichText::new("Every tile in the sheet, for placing a specific edge piece by hand").small().weak());
            let all: Vec<_> = (0..ts.tile_count() as i32).map(|t| tile(&t)).collect();
            brush_group(ui, &tex, ts, &current, &all)
        });
        pick = pick.or(from_sheet.body_returned.flatten());
        if let Some(b) = pick {
            ed.brush = b;
            if matches!(ed.tool, MapTool::Erase | MapTool::Picker) {
                ed.tool = MapTool::Paint;
            }
        }
        ui.separator();
    }

    ui.label(RichText::new("Layers").strong());
    ui.checkbox(&mut ed.auto_layer, "Pick layers automatically")
        .on_hover_text("Each brush paints on its own layer (ground, one per terrain, decorations). Click a layer to paint on it instead.");
    let target = ed.target_layer(m, ts, *level);
    let n = m.level_layers(*level).len();
    for i in (0..n).rev() {
        let (name, mut visible) = {
            let l = &m.level_layers(*level)[i];
            (l.name.clone(), l.visible)
        };
        ui.horizontal(|ui| {
            if ui.checkbox(&mut visible, "").on_hover_text("Show or hide (saved with the map)").changed() {
                ed.checkpoint(m);
                if let Ok(ls) = m.level_layers_mut(*level) {
                    ls[i].visible = visible;
                }
                changed = true;
            }
            let active = if ed.auto_layer { name == target } else { i == ed.layer };
            if ui.selectable_label(active, &name).clicked() {
                ed.layer = i;
                ed.auto_layer = false;
            }
        });
    }
    ui.separator();

    ui.label(RichText::new("Markers").strong());
    ui.horizontal(|ui| {
        ui.label("New markers' type:");
        ui.add(egui::TextEdit::singleline(&mut ed.marker_type).desired_width(90.0))
            .on_hover_text("spawn, door, npc, chest, encounter, light...");
    });
    let mut delete = None;
    let mut select = None;
    for (i, k) in m.markers.iter().enumerate().filter(|(_, k)| mapedit::marker_level(k) == *level) {
        let [r, g, b] = marker_color(k["type"].as_str().unwrap_or(""));
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.5, Color32::from_rgb(r, g, b));
            let label = format!("{}  ({})", k["name"].as_str().unwrap_or("?"), k["type"].as_str().unwrap_or("?"));
            if ui.selectable_label(ed.selected == Some(i), label).clicked() {
                select = Some(i);
            }
            if ui.small_button("x").on_hover_text("Delete marker").clicked() {
                delete = Some(i);
            }
        });
    }
    if let Some(i) = select {
        ed.select(m, Some(i));
    }
    if let Some(i) = delete {
        ed.delete_marker(m, i);
        changed = true;
    }
    if let Some(i) = ed.selected.filter(|&i| i < m.markers.len() && mapedit::marker_level(&m.markers[i]) == *level) {
        changed |= marker_form(ui, m, ed, i);
    }
    changed
}

/// Name, type and properties of the selected marker.
fn marker_form(ui: &mut egui::Ui, m: &mut Tilemap, ed: &mut MapEditor, i: usize) -> bool {
    let mut changed = false;
    ui.add_space(4.0);
    let k = &m.markers[i];
    let mut name = k["name"].as_str().unwrap_or("").to_string();
    let mut kind = k["type"].as_str().unwrap_or("").to_string();
    let f = |key: &str| k[key].as_f64().unwrap_or(0.0);
    let pos = match k["shape"].as_str() {
        Some("rect") => format!("box at {}, {}  size {} × {}", f("x"), f("y"), f("w"), f("h")),
        Some("path") => format!("path from {}, {}", f("x"), f("y")),
        _ => format!("point at {}, {}", f("x"), f("y")),
    };
    ui.label(RichText::new(pos).small().weak());
    egui::Grid::new("marker_form").num_columns(2).show(ui, |ui| {
        ui.label("Name");
        let taken = |n: &str| m.markers.iter().enumerate().any(|(j, o)| j != i && o["name"] == n);
        if ui.text_edit_singleline(&mut name).changed() && !name.trim().is_empty() && !taken(&name) {
            ed.edit_marker(m, i);
            m.markers[i]["name"] = Value::String(name.clone());
            changed = true;
        }
        ui.end_row();
        ui.label("Type");
        if ui.text_edit_singleline(&mut kind).changed() && !kind.trim().is_empty() {
            ed.edit_marker(m, i);
            m.markers[i]["type"] = Value::String(kind.clone());
            changed = true;
        }
        ui.end_row();
    });
    ui.label("Properties (key = value per line)");
    let resp = ui.add(egui::TextEdit::multiline(&mut ed.props_buf).desired_rows(3).desired_width(f32::INFINITY).hint_text("dialogue = Hello!\nhp = 10"));
    if resp.changed() {
        match mapedit::parse_props(&ed.props_buf) {
            Ok(p) => {
                ed.props_err = None;
                if m.markers[i]["props"].as_object() != Some(&p) {
                    ed.edit_marker(m, i);
                    m.markers[i]["props"] = Value::Object(p);
                }
            }
            Err(e) => ed.props_err = Some(e.to_string()),
        }
    }
    if let Some(e) = &ed.props_err {
        ui.label(RichText::new(e).small().color(Color32::from_rgb(255, 120, 120)));
    }
    if ui.small_button("Delete marker").on_hover_text("Delete").clicked() {
        ed.delete_marker(m, i);
        changed = true;
    }
    changed
}
