//! Turning documents into pixels: sprite frames and whole tilemaps.

pub mod decode;
pub mod image;
pub mod draw;
pub mod export;
pub mod lighting;
pub mod map;
pub mod markers;

pub use image::Image;
pub use lighting::PlacedUnit;
pub use map::{RenderOptions, render_map};

use pixelforge_core::Sprite;

/// One frame with its layers stacked bottom to top. `layers`: which to include (default: the visible ones).
pub fn composite(s: &Sprite, frame: usize, layers: Option<&[usize]>) -> Image {
    let mut out = Image::new(s.width, s.height);
    for (li, layer) in s.layers.iter().enumerate() {
        let include = match layers {
            Some(ls) => ls.contains(&li),
            None => layer.visible,
        };
        if !include {
            continue;
        }
        for (i, &p) in s.cels[li][frame].pixels.iter().enumerate() {
            if p != 0 {
                let px = &mut out.data[i * 4..i * 4 + 4];
                let c = image::over(s.color(p), px.try_into().unwrap());
                px.copy_from_slice(&c);
            }
        }
    }
    out
}
