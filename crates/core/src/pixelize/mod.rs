//! Image → pixel-art sprite conversion ("pixelize"). Pure: input is an RGBA buffer plus
//! options, output is an indexed [`Sprite`] (≤ 61 colours) and notes on each decision.
//! Decoding image files is left to the apps.

pub mod background;
pub mod colors;
pub mod grid;
pub mod oklab;
pub mod pil;
pub mod pipeline;
pub mod presets;
pub mod raster;
pub mod recipe;
pub mod sheet;
pub mod sketch;

use serde_json::{Map, Value};

pub use grid::Grid;
pub use pipeline::{
    Background, Cleanup, Dither, GridMode, GridReport, Layout, Outline, PaletteMode, PixelizeOptions, Pixelized, Ramp, SourceKind, Target,
    auto_slice, cutout, integer_scale, pixelize, pixelize_sheet,
};
pub use raster::{Rgb, RgbaImage};
pub use recipe::{Recipe, Slicing};
pub use sheet::{Rect, grid_rects};
pub use sketch::{SketchBackground, SketchOptions, pixelize_sketch};

use crate::color::Rgba;
use crate::{Cel, Layer, Sprite};

/// A one-layer sprite with one cel per frame, shaped like Python's `Sprite.new`.
pub(crate) fn new_sprite(name: &str, width: usize, height: usize, palette: Vec<Rgba>, frames: Vec<Vec<u8>>) -> Sprite {
    let mut extra = Map::new();
    extra.insert("notes".into(), Value::String(String::new()));
    extra.insert("reference".into(), Value::Bool(false));
    extra.insert("annotations".into(), Value::Array(vec![]));
    extra.insert("slices".into(), Value::Array(vec![]));
    Sprite {
        name: name.into(),
        width,
        height,
        palette,
        layers: vec![Layer { name: "base".into(), visible: true }],
        durations: vec![100; frames.len()],
        cels: vec![frames.into_iter().map(|pixels| Cel { pixels }).collect()],
        tags: vec![],
        tile_size: None,
        iso_floor: None,
        terrains: vec![],
        tile_kinds: Default::default(),
        wall_sets: vec![],
        extra,
    }
}
