//! How a sprite was pixelized, stored in the sprite (`"pixelize"`) so it can be re-run with the
//! same settings after the source image changes (a better generation, a hand-fixed source).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::pipeline::{Layout, PixelizeOptions, Pixelized, auto_slice, pixelize, pixelize_sheet};
use super::raster::RgbaImage;
use super::sheet::{Rect, grid_rects};
use crate::{Error, Result, Sprite};

/// How a sheet is cut into slices.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slicing {
    /// `cols` × `rows` cells after `offset`, `gutter` px apart.
    Grid { cols: usize, rows: usize, offset: (usize, usize), gutter: (usize, usize) },
    /// On transparent gutters (or the removed backdrop) at least `gap` px wide.
    Auto { gap: usize },
    Rects(Vec<Rect>),
}

impl Slicing {
    pub fn rects(&self, img: &RgbaImage, opts: &PixelizeOptions) -> Result<Vec<Rect>> {
        let r = match self {
            Slicing::Grid { cols, rows, offset, gutter } => grid_rects(img.width, img.height, *cols, *rows, *offset, *gutter),
            Slicing::Auto { gap } => auto_slice(img, opts, *gap)?,
            Slicing::Rects(r) => r.iter().map(|r| r.clip(img.width, img.height)).collect(),
        };
        if r.is_empty() {
            return Err(Error::Invalid("no slices found".into()));
        }
        Ok(r)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Recipe {
    /// The source image: relative to the workspace when it lies inside it.
    pub source: String,
    /// Part of the source used (e.g. without a watermark strip).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<Rect>,
    /// Sheet slicing, in the (cropped) source's pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slicing: Option<Slicing>,
    #[serde(default = "frames")]
    pub layout: Layout,
    pub options: PixelizeOptions,
}

fn frames() -> Layout {
    Layout::Frames
}

pub const KEY: &str = "pixelize";

impl Recipe {
    pub fn new(source: String, options: PixelizeOptions) -> Recipe {
        Recipe { source, crop: None, slicing: None, layout: Layout::Frames, options }
    }

    /// Run on a decoded source image; the result's sprite carries this recipe.
    pub fn apply(&self, img: &RgbaImage, name: &str) -> Result<Pixelized> {
        let cropped;
        let img = match self.crop {
            Some(c) => {
                cropped = img.crop(c.x, c.y, c.w, c.h);
                &cropped
            }
            None => img,
        };
        let mut r = match &self.slicing {
            Some(s) => pixelize_sheet(img, name, &s.rects(img, &self.options)?, &self.options, self.layout)?,
            None => pixelize(img, name, &self.options)?,
        };
        self.store(&mut r.sprite);
        Ok(r)
    }

    pub fn store(&self, sprite: &mut Sprite) {
        sprite.extra.insert(KEY.into(), serde_json::to_value(self).expect("recipes serialize"));
    }

    pub fn of(sprite: &Sprite) -> Option<Recipe> {
        sprite.extra.get(KEY).cloned().and_then(|v: Value| serde_json::from_value(v).ok())
    }

    /// The source path as stored: relative to `workspace` if inside it.
    pub fn source_for(path: &std::path::Path, workspace: &std::path::Path) -> String {
        let p = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let w = workspace.canonicalize().unwrap_or_else(|_| workspace.to_path_buf());
        p.strip_prefix(&w).map(|r| r.to_string_lossy().into_owned()).unwrap_or_else(|_| p.to_string_lossy().into_owned())
    }

    pub fn source_path(&self, workspace: &std::path::Path) -> std::path::PathBuf {
        let p = std::path::Path::new(&self.source);
        if p.is_absolute() { p.to_path_buf() } else { workspace.join(p) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixelize::pipeline::{Outline, PaletteMode, Ramp, Target};

    #[test]
    fn round_trips_through_a_sprite() {
        let mut s = crate::pixelize::new_sprite("x", 2, 2, vec![[0, 0, 0, 255]], vec![vec![0; 4]]);
        let r = Recipe {
            source: "sources/hero.png".into(),
            crop: Some(Rect::new(0, 0, 768, 728)),
            slicing: Some(Slicing::Grid { cols: 2, rows: 1, offset: (0, 0), gutter: (4, 0) }),
            layout: Layout::Tiles { columns: 4 },
            options: PixelizeOptions {
                target: Target::Exact { w: 16, h: 16 },
                outline: Outline::Selective,
                palette: PaletteMode::Ramps(vec![Ramp { name: "grass".into(), colors: vec![[1, 2, 3, 255]], weights: vec![] }]),
                ..Default::default()
            },
        };
        r.store(&mut s);
        let json = s.to_json();
        let back = Sprite::from_json(json).unwrap();
        assert_eq!(Recipe::of(&back), Some(r));
    }
}
