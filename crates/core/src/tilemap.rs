//! Tilemaps: layers of tile indices over a tileset, orthogonal or isometric with stacked levels.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{Error, Result};

pub const FORMAT: &str = "pixelforge-map/1";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Orientation {
    #[default]
    Orthogonal,
    Isometric,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MapLayer {
    pub name: String,
    /// Tile index per cell, row-major; -1 = empty.
    pub cells: Vec<i32>,
    pub visible: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tilemap {
    pub name: String,
    pub tileset: String,
    pub cols: usize,
    pub rows: usize,
    pub orientation: Orientation,
    /// Level 0's layers.
    pub layers: Vec<MapLayer>,
    /// Floors above level 0 (isometric only).
    pub levels: Vec<Vec<MapLayer>>,
    /// Pixels between levels; 0 = tile height minus floor height.
    pub level_height: usize,
    /// Spawns, triggers, paths, lights: kept as JSON until the marker model is ported.
    pub markers: Vec<Value>,
    pub extra: Map<String, Value>,
}

#[derive(Serialize, Deserialize)]
struct RawLayer {
    name: String,
    #[serde(default = "yes")]
    visible: bool,
    cells: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Raw {
    format: String,
    name: String,
    tileset: String,
    cols: usize,
    rows: usize,
    #[serde(default)]
    orientation: Orientation,
    layers: Vec<RawLayer>,
    #[serde(default)]
    levels: Vec<Vec<RawLayer>>,
    #[serde(default)]
    level_height: usize,
    #[serde(default)]
    markers: Vec<Value>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn yes() -> bool {
    true
}

impl MapLayer {
    pub fn get(&self, cols: usize, x: usize, y: usize) -> i32 {
        self.cells[y * cols + x]
    }
}

impl Tilemap {
    pub fn level_count(&self) -> usize {
        1 + self.levels.len()
    }

    pub fn level_layers(&self, level: usize) -> &[MapLayer] {
        if level == 0 { &self.layers } else { &self.levels[level - 1] }
    }

    pub fn level_layers_mut(&mut self, level: usize) -> Result<&mut Vec<MapLayer>> {
        let n = self.levels.len();
        match level {
            0 => Ok(&mut self.layers),
            l if l <= n => Ok(&mut self.levels[l - 1]),
            _ => Err(Error::Invalid(format!("No level {level}; map has levels 0..{n}"))),
        }
    }

    pub fn from_json(value: Value) -> Result<Tilemap> {
        let raw: Raw = serde_json::from_value(value)?;
        if raw.format != FORMAT {
            return Err(Error::Invalid(format!("Not a map: format is {:?}", raw.format)));
        }
        let (cols, rows) = (raw.cols, raw.rows);
        let parse = |l: RawLayer| -> Result<MapLayer> {
            let cells = l
                .cells
                .iter()
                .flat_map(|r| r.split_whitespace())
                .map(|v| v.parse::<i32>().map_err(|_| Error::Invalid(format!("Layer {}: bad cell {v:?}", l.name))))
                .collect::<Result<Vec<_>>>()?;
            if l.cells.len() != rows || cells.len() != cols * rows {
                return Err(Error::Invalid(format!("Layer {} does not match the map size", l.name)));
            }
            Ok(MapLayer { name: l.name, cells, visible: l.visible })
        };
        Ok(Tilemap {
            name: raw.name,
            tileset: raw.tileset,
            cols,
            rows,
            orientation: raw.orientation,
            layers: raw.layers.into_iter().map(parse).collect::<Result<_>>()?,
            levels: raw.levels.into_iter().map(|lv| lv.into_iter().map(parse).collect()).collect::<Result<_>>()?,
            level_height: raw.level_height,
            markers: raw.markers,
            extra: raw.extra,
        })
    }

    pub fn to_json(&self) -> Value {
        let layer = |l: &MapLayer| RawLayer {
            name: l.name.clone(),
            visible: l.visible,
            cells: l.cells.chunks(self.cols).map(|r| r.iter().map(i32::to_string).collect::<Vec<_>>().join(" ")).collect(),
        };
        let raw = Raw {
            format: FORMAT.into(),
            name: self.name.clone(),
            tileset: self.tileset.clone(),
            cols: self.cols,
            rows: self.rows,
            orientation: self.orientation,
            layers: self.layers.iter().map(layer).collect(),
            levels: self.levels.iter().map(|lv| lv.iter().map(layer).collect()).collect(),
            level_height: self.level_height,
            markers: self.markers.clone(),
            extra: self.extra.clone(),
        };
        serde_json::to_value(raw).expect("maps always serialize")
    }

    pub fn load(path: &Path) -> Result<Tilemap> {
        Tilemap::from_json(serde_json::from_str(&std::fs::read_to_string(path)?)?)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        crate::save_json(path, &self.to_json())
    }
}
