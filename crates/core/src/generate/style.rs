//! A project's art style (`.pixelforge/style.json`): the words added to every description, the
//! palette every result is locked to, and the view, outline, detail and sizes new requests start
//! from. One style per workspace keeps a set of generated assets looking like one game.

use std::collections::BTreeMap;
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
    /// Default size of images without a role.
    pub image: u32,
    /// What kind of thing an image is (prop, building, item, creature): extra words, a view and
    /// a size relative to a character. Roles not listed here use the built-in defaults.
    pub roles: BTreeMap<String, Role>,
}

/// How one kind of image is asked for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Role {
    /// Added to the description (before the style's own words).
    pub words: String,
    /// Camera view for this role ("" = the style's).
    pub view: String,
    /// Default size in character frames: 1 is as big as a character's frame, 0.5 half that.
    pub scale: f64,
}

impl Default for Role {
    fn default() -> Self {
        Role { words: String::new(), view: String::new(), scale: 1.0 }
    }
}

/// The roles every style has unless it overrides them.
pub const ROLES: [&str; 4] = ["prop", "building", "item", "creature"];

fn builtin_role(name: &str) -> Option<Role> {
    let r = |words: &str, view: &str, scale: f64| Some(Role { words: words.into(), view: view.into(), scale });
    match name {
        "prop" => r("a single isolated object on a plain empty background, no ground, no shadow, nothing around it", "", 1.0),
        "building" => r("a single whole building on a plain empty background, its front wall facing the viewer, not isometric, no ground, no garden, nothing around it", "high top-down", 3.0),
        "item" => r("a single small item icon on a plain empty background, nothing around it", "", 0.5),
        "creature" => r("a single animal, whole body, on a plain empty background, no ground, nothing around it", "", 0.75),
        _ => None,
    }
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
            roles: BTreeMap::new(),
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

    /// A role's settings: the style's own, else the built-in ones.
    pub fn role(&self, name: &str) -> Option<Role> {
        self.roles.get(name).cloned().or_else(|| builtin_role(name))
    }

    /// The canvas for an image `scale` character frames wide and high: whole multiples of 4,
    /// 16–512, and square when a side is under 32 (PixelLab's limits).
    pub fn size_for(&self, scale: (f64, f64)) -> (u32, u32) {
        let px = |f: f64| (((f * self.character as f64) / 4.0).round() as u32 * 4).clamp(16, 512);
        let (mut w, mut h) = (px(scale.0), px(scale.1));
        if (w < 32 || h < 32) && w != h {
            if w.max(h) >= 32 {
                w = w.max(32);
                h = h.max(32);
            } else {
                w = w.max(h);
                h = w;
            }
        }
        (w, h)
    }

    /// The request as it is sent: the style's words added to its descriptions. (The request
    /// itself is stored without them, so regenerating under a changed style uses the new words.)
    pub fn apply(&self, req: &Request) -> Request {
        let words = self.description.trim();
        let add_words = |d: &str, words: &str| if words.is_empty() || d.trim().is_empty() || d.contains(words) { d.to_string() } else { format!("{}, {words}", d.trim_end()) };
        let add = |d: &str| add_words(d, words);
        let mut r = req.clone();
        match &mut r {
            Request::Image { prompt, role, .. } => {
                let role_words = role.as_deref().and_then(|n| self.role(n)).map(|r| r.words).unwrap_or_default();
                *prompt = add(&add_words(prompt, role_words.trim()));
            }
            Request::Character { prompt, .. } => *prompt = add(prompt),
            Request::Tileset { base, painted, .. } => {
                *base = add(base);
                *painted = add(painted);
            }
            Request::Animate { .. } => {}
        }
        r
    }
}
