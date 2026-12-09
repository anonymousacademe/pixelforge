//! A workspace folder: sprites at the top level, maps in `maps/`.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::{Sprite, Tilemap, sprite, tilemap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DocKind {
    Sprite,
    Map,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DocEntry {
    pub kind: DocKind,
    pub name: String,
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
    /// For sprites: whether it's a tileset. For maps: the tileset name.
    pub detail: String,
}

/// Every pixelforge document in the folder, sprites then maps, by name. Other JSON is skipped.
pub fn scan(dir: &Path) -> Vec<DocEntry> {
    let mut out = Vec::new();
    for (kind, folder) in [(DocKind::Sprite, dir.to_path_buf()), (DocKind::Map, dir.join("maps"))] {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for path in entries.flatten().map(|e| e.path()) {
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
            let detail = match (kind, v["format"].as_str()) {
                (DocKind::Sprite, Some(sprite::FORMAT)) => if v["tile_size"].is_array() { "tileset" } else { "" }.to_string(),
                (DocKind::Map, Some(tilemap::FORMAT)) => v["tileset"].as_str().unwrap_or("").to_string(),
                _ => continue,
            };
            out.push(DocEntry {
                kind,
                name: path.file_stem().unwrap().to_string_lossy().into_owned(),
                modified: std::fs::metadata(&path).and_then(|m| m.modified()).ok(),
                path,
                detail,
            });
        }
    }
    out.sort_by_key(|d| (d.kind, d.name.to_lowercase()));
    out
}

pub fn sprite_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.json"))
}

pub fn load_sprite(dir: &Path, name: &str) -> crate::Result<Sprite> {
    Sprite::load(&sprite_path(dir, name))
}

pub fn load_map(dir: &Path, name: &str) -> crate::Result<Tilemap> {
    Tilemap::load(&dir.join("maps").join(format!("{name}.json")))
}
