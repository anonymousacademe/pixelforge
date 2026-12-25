//! A project's art style (`.pixelforge/style.json`): the words added to every description, the
//! palette every result is locked to, and the view, outline, detail and sizes new requests start
//! from. One style per workspace keeps a set of generated assets looking like one game.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{DETAILS, OUTLINES, Request, VIEWS};
use crate::color::{Rgba, parse_hex};
use crate::Result;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    pub name: String,
    /// Added to every description, e.g. "cozy storybook pixel art, warm soft colours".
    pub description: String,
    /// Hex colours every result is locked to (empty: each result keeps its own colours).
    pub palette: Vec<String>,
    pub view: String,
    pub outline: String,
    pub detail: String,
    /// Map tile size (16, 24 or 32).
    pub tile: u32,
    /// Character frame size.
    pub character: u32,
    /// Default size of images (props, items, creatures).
    pub image: u32,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            name: String::new(),
            description: String::new(),
            palette: Vec::new(),
            view: VIEWS[1].into(),
            outline: OUTLINES[0].into(),
            detail: DETAILS[1].into(),
            tile: 16,
            character: 32,
            image: 32,
        }
    }
}

impl Style {
    pub fn path(workspace: &Path) -> PathBuf {
        workspace.join(".pixelforge").join("style.json")
    }

    /// The workspace's style, if it has one.
    pub fn load(workspace: &Path) -> Result<Option<Style>> {
        match std::fs::read_to_string(Self::path(workspace)) {
            Ok(t) => {
                let s: Style = serde_json::from_str(&t)?;
                s.colors()?;
                Ok(Some(s))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, workspace: &Path) -> Result<()> {
        crate::save_json(&Self::path(workspace), self)
    }

    pub fn colors(&self) -> Result<Vec<Rgba>> {
        self.palette.iter().map(|c| parse_hex(c)).collect()
    }

    /// The request as it is sent: the style's words added to its descriptions. (The request
    /// itself is stored without them, so regenerating under a changed style uses the new words.)
    pub fn apply(&self, req: &Request) -> Request {
        let words = self.description.trim();
        let add = |d: &str| if words.is_empty() || d.trim().is_empty() || d.contains(words) { d.to_string() } else { format!("{}, {words}", d.trim_end()) };
        let mut r = req.clone();
        match &mut r {
            Request::Image { prompt, .. } | Request::Character { prompt, .. } => *prompt = add(prompt),
            Request::Tileset { base, painted, .. } => {
                *base = add(base);
                *painted = add(painted);
            }
            Request::Animate { .. } => {}
        }
        r
    }
}
