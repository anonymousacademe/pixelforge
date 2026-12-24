//! pixelforge documents, readable and writable in the same JSON files as the Python version
//! (`pixelforge/1` sprites, `pixelforge-map/1` maps), so existing art opens unchanged.

pub mod assets;
pub mod autotile;
pub mod color;
pub mod generate;
pub mod iso;
pub mod lint;
pub mod mapedit;
pub mod markers;
pub mod ops;
pub mod palette;
pub mod pixelize;
pub mod pyfmt;
pub mod sprite;
pub mod template;
pub mod tiled;
pub mod tilemap;
pub mod walls;
pub mod workspace;

pub use color::Rgba;
pub use sprite::{Cel, Layer, Sprite};
pub use tilemap::{MapLayer, Orientation, Tilemap};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Write-then-rename, so another program watching the file never reads half of it.
pub(crate) fn save_json(path: &std::path::Path, value: &impl serde::Serialize) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(value)?)?;
    std::fs::rename(tmp, path)?;
    Ok(())
}
