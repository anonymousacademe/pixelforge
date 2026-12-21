//! A tileset's game properties: which terrains and tiles block movement. Saved in the tileset
//! (`terrain_props`, `tile_props`) and used by the game export.

use eframe::egui::{self, Color32, RichText, Stroke, TextureHandle};
use pixelforge_core::Sprite;
use pixelforge_render::export::tile_table;
use serde_json::{Map, Value, json};

use crate::editor::Editor;
use crate::mapeditor::thumb;

fn obj<'a>(s: &'a mut Sprite, key: &str) -> &'a mut Map<String, Value> {
    let v = s.extra.entry(key.to_string()).or_insert_with(|| json!({}));
    if !v.is_object() {
        *v = json!({});
    }
    v.as_object_mut().expect("made an object above")
}

/// Set or clear one property of a tile or terrain entry, dropping empty entries.
fn set_prop(s: &mut Sprite, table: &str, key: &str, prop: &str, value: Option<bool>) {
    let t = obj(s, table);
    let entry = t.entry(key.to_string()).or_insert_with(|| json!({}));
    if let Some(e) = entry.as_object_mut() {
        match value {
            Some(b) => {
                e.insert(prop.into(), b.into());
            }
            None => {
                e.remove(prop);
            }
        }
        if e.is_empty() {
            t.remove(key);
        }
    }
}

/// The Game properties section for tilesets. Returns whether the tileset changed.
pub fn tileset_props(ui: &mut egui::Ui, s: &mut Sprite, ed: &mut Editor, tex: Option<&TextureHandle>) -> bool {
    let mut changed = false;
    egui::CollapsingHeader::new("Game properties").id_salt("game_props").default_open(false).show(ui, |ui| {
        ui.label(RichText::new("What blocks the player in the game export. Walls from wall sets always block their edge.").small().weak());
        if !s.terrains.is_empty() {
            ui.label(RichText::new("Terrains").strong());
            for i in 0..s.terrains.len() {
                let name = s.terrains[i].name.clone();
                let mut solid = s.extra.get("terrain_props").and_then(|t| t[&name]["solid"].as_bool()).unwrap_or(false);
                if ui.checkbox(&mut solid, format!("{name} blocks movement")).changed() {
                    ed.checkpoint(s);
                    set_prop(s, "terrain_props", &name, "solid", solid.then_some(true));
                    ed.unsaved = true;
                    changed = true;
                }
            }
        }
        let Some(tex) = tex else { return };
        ui.label(RichText::new("Tiles").strong());
        ui.label(RichText::new("Click to cycle: automatic, solid (red), walkable (green).").small().weak());
        let Ok(table) = tile_table(s) else { return };
        let mut click = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(3.0, 3.0);
            for (&t, p) in &table {
                let explicit = s.extra.get("tile_props").and_then(|tp| tp[t.to_string()]["solid"].as_bool());
                let solid = p["solid"].as_bool().unwrap_or(false);
                let tip = format!(
                    "tile #{t}: {}{}",
                    if solid { "solid" } else { "walkable" },
                    if explicit.is_some() { " (set by hand)" } else { " (automatic)" }
                );
                let resp = thumb(ui, tex, s, Some(t as i32), false, &tip);
                let r = resp.rect;
                if solid {
                    ui.painter().rect_filled(r, 3.0, Color32::from_rgba_unmultiplied(255, 60, 60, 70));
                }
                if let Some(b) = explicit {
                    let c = if b { Color32::from_rgb(255, 80, 80) } else { Color32::from_rgb(80, 220, 120) };
                    ui.painter().rect_stroke(r, 3.0, Stroke::new(2.0, c), egui::StrokeKind::Inside);
                }
                if resp.clicked() {
                    click = Some((t, explicit));
                }
            }
        });
        if let Some((t, explicit)) = click {
            let next = match explicit {
                None => Some(true),
                Some(true) => Some(false),
                Some(false) => None,
            };
            ed.checkpoint(s);
            set_prop(s, "tile_props", &t.to_string(), "solid", next);
            ed.unsaved = true;
            changed = true;
        }
    });
    changed
}
