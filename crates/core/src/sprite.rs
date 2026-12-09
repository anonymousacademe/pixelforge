//! Sprites: indexed-color layers × frames. Tilesets are sprites with a tile size.

use std::path::Path;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::color::{self, Rgba};
use crate::{Error, Result};

pub const FORMAT: &str = "pixelforge/1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub name: String,
    #[serde(default = "yes")]
    pub visible: bool,
}

/// One layer's pixels in one frame: palette indices, row-major, 0 = transparent.
#[derive(Clone, Debug, PartialEq)]
pub struct Cel {
    pub pixels: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tag {
    pub name: String,
    pub start: usize,
    pub end: usize,
    #[serde(default = "forward")]
    pub direction: String,
}

/// An autotile terrain: 5 hand-drawn source tiles expanded into the 47 blob tiles.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Terrain {
    pub name: String,
    pub source: Vec<i32>,
    #[serde(default)]
    pub tiles: IndexMap<String, i32>,
    #[serde(default)]
    pub kind: String,
}

/// Auto-joining iso walls: key ("west:door:3", "post", ...) → tile index.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WallSet {
    pub name: String,
    pub style: Value,
    #[serde(default)]
    pub tiles: IndexMap<String, i32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sprite {
    pub name: String,
    pub width: usize,
    pub height: usize,
    /// Palette index i (1-based) → palette[i - 1].
    pub palette: Vec<Rgba>,
    pub layers: Vec<Layer>,
    /// Milliseconds per frame.
    pub durations: Vec<u32>,
    /// cels[layer][frame]
    pub cels: Vec<Vec<Cel>>,
    pub tags: Vec<Tag>,
    pub tile_size: Option<[usize; 2]>,
    pub iso_floor: Option<[usize; 2]>,
    pub terrains: Vec<Terrain>,
    pub tile_kinds: IndexMap<String, String>,
    pub wall_sets: Vec<WallSet>,
    /// Fields this version doesn't model yet (notes, slices, annotations, tile_props, ...),
    /// kept so saving never drops them.
    pub extra: Map<String, Value>,
}

fn yes() -> bool {
    true
}

fn forward() -> String {
    "forward".into()
}

/// The JSON shape, field for field.
#[derive(Serialize, Deserialize)]
struct Raw {
    name: String,
    width: usize,
    height: usize,
    palette: Vec<String>,
    layers: Vec<Layer>,
    durations: Vec<u32>,
    cels: Vec<Vec<String>>,
    #[serde(default)]
    tags: Vec<Tag>,
    #[serde(default)]
    tile_size: Option<[usize; 2]>,
    #[serde(default)]
    terrains: Vec<Terrain>,
    #[serde(default)]
    iso_floor: Option<[usize; 2]>,
    #[serde(default)]
    tile_kinds: IndexMap<String, String>,
    #[serde(default)]
    wall_sets: Vec<WallSet>,
    format: String,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

impl Sprite {
    pub fn frame_count(&self) -> usize {
        self.durations.len()
    }

    pub fn color(&self, index: u8) -> Rgba {
        if index == 0 { [0, 0, 0, 0] } else { self.palette[index as usize - 1] }
    }

    /// (tile_w, tile_h, columns, rows) for a tileset.
    pub fn tile_grid(&self) -> Option<(usize, usize, usize, usize)> {
        let [tw, th] = self.tile_size?;
        Some((tw, th, self.width / tw, self.height / th))
    }

    pub fn tile_count(&self) -> usize {
        self.tile_grid().map_or(0, |(_, _, c, r)| c * r)
    }

    pub fn tile_origin(&self, index: usize) -> Option<(usize, usize)> {
        let (tw, th, cols, rows) = self.tile_grid()?;
        (index < cols * rows).then(|| ((index % cols) * tw, (index / cols) * th))
    }

    /// Grow or crop the canvas, keeping pixels anchored at the top-left (Python `Sprite.resize`).
    pub fn resize(&mut self, width: usize, height: usize) -> Result<()> {
        // Generous: high-res iso tilesets grow tall as terrains and wall sets append rows.
        if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) {
            return Err(Error::Invalid("Width and height must be between 1 and 4096".into()));
        }
        let (ow, oh) = (self.width, self.height);
        for cel in self.cels.iter_mut().flatten() {
            let mut out = vec![0u8; width * height];
            for y in 0..height.min(oh) {
                let n = width.min(ow);
                out[y * width..y * width + n].copy_from_slice(&cel.pixels[y * ow..y * ow + n]);
            }
            cel.pixels = out;
        }
        self.width = width;
        self.height = height;
        Ok(())
    }

    pub fn from_json(value: Value) -> Result<Sprite> {
        let raw: Raw = serde_json::from_value(value)?;
        if raw.format != FORMAT {
            return Err(Error::Invalid(format!("Not a sprite: format is {:?}", raw.format)));
        }
        let palette = raw.palette.iter().map(|c| color::parse_hex(c)).collect::<Result<Vec<_>>>()?;
        let frames = raw.durations.len();
        if raw.cels.len() != raw.layers.len() * frames {
            return Err(Error::Invalid(format!("{}: expected {} cels, found {}", raw.name, raw.layers.len() * frames, raw.cels.len())));
        }
        let mut cels = Vec::with_capacity(raw.layers.len());
        for chunk in raw.cels.chunks(frames.max(1)).take(raw.layers.len()) {
            let mut layer = Vec::with_capacity(frames);
            for rows in chunk {
                if rows.len() != raw.height || rows.iter().any(|r| r.chars().count() != raw.width) {
                    return Err(Error::Invalid(format!("{}: a cel does not match the sprite size", raw.name)));
                }
                let pixels = rows
                    .iter()
                    .flat_map(|r| r.chars())
                    .map(|ch| match color::grid_index(ch) {
                        Some(i) if (i as usize) <= palette.len() => Ok(i),
                        _ => Err(Error::Invalid(format!("{}: pixel {ch:?} is not in the palette", raw.name))),
                    })
                    .collect::<Result<Vec<_>>>()?;
                layer.push(Cel { pixels });
            }
            cels.push(layer);
        }
        Ok(Sprite {
            name: raw.name,
            width: raw.width,
            height: raw.height,
            palette,
            layers: raw.layers,
            durations: raw.durations,
            cels,
            tags: raw.tags,
            tile_size: raw.tile_size,
            iso_floor: raw.iso_floor,
            terrains: raw.terrains,
            tile_kinds: raw.tile_kinds,
            wall_sets: raw.wall_sets,
            extra: raw.extra,
        })
    }

    pub fn to_json(&self) -> Value {
        let rows = |cel: &Cel| -> Vec<String> {
            cel.pixels.chunks(self.width).map(|r| r.iter().map(|&i| color::grid_char(i)).collect()).collect()
        };
        let raw = Raw {
            name: self.name.clone(),
            width: self.width,
            height: self.height,
            palette: self.palette.iter().map(|&c| color::to_hex(c)).collect(),
            layers: self.layers.clone(),
            durations: self.durations.clone(),
            cels: self.cels.iter().flatten().map(rows).collect(),
            tags: self.tags.clone(),
            tile_size: self.tile_size,
            terrains: self.terrains.clone(),
            iso_floor: self.iso_floor,
            tile_kinds: self.tile_kinds.clone(),
            wall_sets: self.wall_sets.clone(),
            format: FORMAT.into(),
            extra: self.extra.clone(),
        };
        serde_json::to_value(raw).expect("sprites always serialize")
    }

    pub fn load(path: &Path) -> Result<Sprite> {
        Sprite::from_json(serde_json::from_str(&std::fs::read_to_string(path)?)?)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        crate::save_json(path, &self.to_json())
    }
}
