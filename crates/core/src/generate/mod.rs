//! Generating art with an AI service (PixelLab first): what to ask for, what it costs, and how
//! the results become ordinary pixelforge sprites and tilesets. No networking here; the
//! `pixelforge-gen` crate talks to the services.
//!
//! Every generated document records where it came from (`"generated"`: provider, request, ids,
//! cost, date) and gets asset metadata (source, terms, tags), so it can be found, credited and
//! regenerated later. Spending is logged per workspace in `.pixelforge/generations.jsonl`.

pub mod convert;
pub mod check;
pub mod kit;
pub mod style;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::assets::Meta;
use crate::{Result, Sprite};

/// Key of the provenance record in a generated sprite.
pub const KEY: &str = "generated";
/// PixelLab's terms, recorded on everything it makes.
pub const PIXELLAB_TERMS: &str = "PixelLab terms: you own it; not for AI training";

/// Camera views PixelLab understands.
pub const VIEWS: [&str; 3] = ["low top-down", "high top-down", "side"];
pub const OUTLINES: [&str; 4] = ["single color black outline", "single color outline", "selective outline", "lineless"];
pub const DETAILS: [&str; 3] = ["low detail", "medium detail", "highly detailed"];
/// Template animations that run on any character (PixelLab's `template_action`), and the tag
/// name each becomes.
pub const CHARACTER_ANIMATIONS: [(&str, &str); 9] = [
    ("walking", "walk"),
    ("idle breathing", "idle"),
    ("running", "run"),
    ("full sprinting", "sprint"),
    ("punch", "punch"),
    ("high kick", "kick"),
    ("swoop kick", "swoop_kick"),
    ("two punch combo", "combo"),
    ("uppercut", "uppercut"),
];

fn yes() -> bool {
    true
}

/// Which of the provider's models to use: the cheap one, or a better one that copies the look of
/// reference assets (`style_from`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    /// PixelLab's standard models: about 1 generation.
    #[default]
    Standard,
    /// One better image (PixelLab Pro Flash): 5–9 generations.
    Flash,
    /// A set of candidates to pick from (PixelLab Pro): 10–25 generations for the set; Pro
    /// tilesets cost 15.
    Pro,
}

impl Quality {
    pub fn is_standard(&self) -> bool {
        *self == Quality::Standard
    }

    pub fn label(&self) -> &'static str {
        match self {
            Quality::Standard => "standard",
            Quality::Flash => "flash",
            Quality::Pro => "pro",
        }
    }
}

/// What a PixelLab Pro image costs and how many candidates it returns, by canvas size (their
/// published ladder, by the longer side).
pub fn pro_image_cost(width: u32, height: u32) -> (f64, usize) {
    match width.max(height) {
        0..=32 => (10.0, 64),
        33..=35 => (15.0, 49),
        36..=41 => (15.0, 36),
        42 => (15.0, 25),
        43..=50 => (10.0, 25),
        51..=64 => (10.0, 16),
        65..=84 => (15.0, 9),
        85 => (15.0, 16),
        86..=128 => (10.0, 4),
        129..=170 => (15.0, 4),
        171..=256 => (10.0, 1),
        257..=341 => (15.0, 1),
        _ => (25.0, 1),
    }
}

/// What a PixelLab Pro Flash image costs, by its longer side.
pub fn flash_image_cost(width: u32, height: u32) -> f64 {
    match width.max(height) {
        0..=96 => 5.0,
        97..=208 => 6.0,
        _ => 9.0,
    }
}

/// What to generate. Serialized into the result so it can be run again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Request {
    /// One still image: a prop, item, creature or portrait.
    Image {
        prompt: String,
        width: u32,
        height: u32,
        view: String,
        outline: String,
        detail: String,
        #[serde(default = "yes")]
        transparent: bool,
        /// What kind of thing it is (prop, building, item, creature): the style adds that role's
        /// words when it is sent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
        #[serde(default, skip_serializing_if = "Quality::is_standard")]
        quality: Quality,
        /// Workspace assets whose look the result copies (better models only).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        style_from: Vec<String>,
        #[serde(default)]
        seed: Option<u64>,
    },
    /// A character facing 4 or 8 ways, with template animations (walk, idle, ...).
    Character {
        prompt: String,
        /// Frame size in pixels (square, 32–256).
        size: u32,
        view: String,
        outline: String,
        detail: String,
        /// 4 (down, up, left, right) or 8 (plus diagonals).
        directions: u8,
        /// PixelLab template actions, e.g. "walking", "idle breathing".
        animations: Vec<String>,
        /// Frames per animation (a multiple of 4, 4–16).
        #[serde(default = "eight")]
        frames: u32,
        /// Mirror the east-facing clips from the west ones instead of paying for them.
        #[serde(default = "yes")]
        mirror_east: bool,
        #[serde(default)]
        seed: Option<u64>,
    },
    /// A map tileset between two terrains, made into a base fill plus one auto-tiling terrain.
    Tileset {
        /// The terrain that fills the map (PixelLab's upper terrain), e.g. "short green grass".
        base: String,
        /// The terrain painted over it with auto-tiling (PixelLab's lower terrain), e.g. "pond water".
        painted: String,
        /// The painted terrain's name in the editor, e.g. "water".
        terrain_name: String,
        /// 16, 24 or 32.
        tile: u32,
        #[serde(default = "yes")]
        base_walkable: bool,
        #[serde(default)]
        painted_walkable: bool,
        /// Add the terrain to this existing tileset, on its base, instead of making a new one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        into: Option<String>,
        /// Side-view platforms (a platformer's ground) instead of top-down terrain: `painted` is
        /// the platform body, `base` its top surface (grass, snow; may be empty), and the rest
        /// of the map is transparent sky.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        side: bool,
        #[serde(default, skip_serializing_if = "Quality::is_standard")]
        quality: Quality,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        style_from: Vec<String>,
        #[serde(default)]
        seed: Option<u64>,
    },
    /// Animate a frame of an existing sprite from a text description of the motion.
    Animate {
        /// The workspace sprite to animate.
        sprite: String,
        #[serde(default)]
        frame: usize,
        /// Start from the first frame of this animation (e.g. "idle_right") instead of `frame`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pose: Option<String>,
        /// e.g. "idle bounce", "flapping its wings".
        motion: String,
        /// Tag name for the new frames, e.g. "idle".
        tag: String,
        /// A multiple of 4 from 4 to 40.
        frames: u32,
        #[serde(default)]
        seed: Option<u64>,
    },
}

fn eight() -> u32 {
    8
}

/// The PixelLab directions a character needs to be generated in (the rest are mirrored). Two
/// directions is left and right only, for side-view games.
pub fn character_directions(directions: u8, mirror_east: bool) -> Vec<&'static str> {
    let all: &[&str] = match directions {
        8 => &["south", "north", "west", "east", "south-west", "south-east", "north-west", "north-east"],
        2 => &["west", "east"],
        _ => &["south", "north", "west", "east"],
    };
    all.iter().copied().filter(|d| !(mirror_east && d.contains("east"))).collect()
}

/// Generations an animation costs per direction, by frame count (PixelLab's published table
/// for sprites up to about 80×80; bigger sprites can cost more).
pub fn animation_cost(frames: u32) -> f64 {
    match frames {
        0..=8 => 1.0,
        9..=16 => 2.0,
        17..=24 => 3.0,
        25..=32 => 4.0,
        _ => 6.0,
    }
}

impl Request {
    /// A short name for the mode, for labels and the ledger.
    pub fn mode(&self) -> &'static str {
        match self {
            Request::Image { .. } => "image",
            Request::Character { .. } => "character",
            Request::Tileset { .. } => "tileset",
            Request::Animate { .. } => "animate",
        }
    }

    /// The description to show and to search by.
    pub fn summary(&self) -> String {
        match self {
            Request::Image { prompt, .. } | Request::Character { prompt, .. } => prompt.clone(),
            Request::Tileset { painted, into: Some(t), .. } => format!("{painted} added to {t}"),
            Request::Tileset { base, painted, side: true, .. } if base.trim().is_empty() => format!("{painted} platforms"),
            Request::Tileset { base, painted, side: true, .. } => format!("{painted} platforms topped with {base}"),
            Request::Tileset { base, painted, .. } => format!("{painted} on {base}"),
            Request::Animate { sprite, motion, .. } => format!("{sprite}: {motion}"),
        }
    }

    /// Estimated generations (PixelLab's published prices; the real cost is read back afterwards).
    pub fn estimate(&self) -> f64 {
        match self {
            Request::Image { width, height, quality: Quality::Pro, .. } => pro_image_cost(*width, *height).0,
            Request::Image { width, height, quality: Quality::Flash, .. } => flash_image_cost(*width, *height),
            Request::Image { width, height, .. } => ((*width as f64 * *height as f64) / 65536.0).ceil().max(1.0),
            Request::Character { size, directions, animations, frames, mirror_east, .. } => {
                let create = 1.0 + ((*size as f64).powi(2) * 8.0 / 65536.0).ceil();
                let dirs = character_directions(*directions, *mirror_east).len() as f64;
                create + animations.len() as f64 * dirs * animation_cost(*frames)
            }
            Request::Tileset { quality: Quality::Standard, .. } => 1.0,
            Request::Tileset { .. } => 15.0,
            Request::Animate { frames, .. } => animation_cost(*frames),
        }
    }

    /// Check the parameters before spending anything.
    pub fn validate(&self) -> Result<()> {
        let bad = |m: String| Err(crate::Error::Invalid(m));
        match self {
            Request::Image { prompt, width, height, quality, style_from, .. } => {
                if prompt.trim().is_empty() {
                    return bad("describe the image".into());
                }
                if *quality == Quality::Flash && (*width > 256 || *height > 256) {
                    return bad("flash images are at most 256×256".into());
                }
                if quality.is_standard() && !style_from.is_empty() {
                    return bad("copying the look of other assets (style_from) needs flash or pro".into());
                }
                if *width < 16 || *height < 16 || width % 4 != 0 || height % 4 != 0 || width * height > 512 * 512 {
                    return bad("image size: each side at least 16 and divisible by 4, at most 512×512 in area".into());
                }
                if (*width < 32 || *height < 32) && width != height {
                    return bad("images smaller than 32 px must be square".into());
                }
            }
            Request::Character { prompt, size, directions, animations, frames, .. } => {
                if prompt.trim().is_empty() {
                    return bad("describe the character".into());
                }
                if !(32..=256).contains(size) {
                    return bad("character size must be 32–256 px".into());
                }
                if ![2, 4, 8].contains(directions) {
                    return bad("directions must be 2 (left and right), 4 or 8".into());
                }
                if let Some(a) = animations.iter().find(|a| !CHARACTER_ANIMATIONS.iter().any(|(t, _)| t == a)) {
                    return bad(format!("unknown animation \"{a}\""));
                }
                if *frames < 4 || *frames > 16 || frames % 4 != 0 {
                    return bad("animation frames: 4, 8, 12 or 16".into());
                }
            }
            Request::Tileset { base, painted, terrain_name, tile, into, side, quality, style_from, .. } => {
                if *side {
                    if painted.trim().is_empty() {
                        return bad("describe the platforms".into());
                    }
                    if into.is_some() {
                        return bad("platforms are made as a tileset of their own".into());
                    }
                    if *tile != 16 && *tile != 32 {
                        return bad("platform tiles are 16 or 32 px".into());
                    }
                } else if (into.is_none() && base.trim().is_empty()) || painted.trim().is_empty() {
                    return bad("describe both terrains".into());
                }
                if *quality == Quality::Flash {
                    return bad("tilesets are standard or pro".into());
                }
                if quality.is_standard() && !style_from.is_empty() {
                    return bad("copying the look of other assets (style_from) needs a pro tileset".into());
                }
                crate::assets::check_name(terrain_name)?;
                if ![16, 24, 32].contains(tile) {
                    return bad("tile size must be 16, 24 or 32".into());
                }
            }
            Request::Animate { sprite, motion, frames, tag, .. } => {
                if sprite.is_empty() || motion.trim().is_empty() || tag.trim().is_empty() {
                    return bad("pick a sprite, describe the motion and name the animation".into());
                }
                if *frames < 4 || *frames > 40 || frames % 4 != 0 {
                    return bad("frames: a multiple of 4 from 4 to 40".into());
                }
            }
        }
        Ok(())
    }
}

/// The tag name a PixelLab template action becomes.
pub fn animation_tag(action: &str) -> String {
    CHARACTER_ANIMATIONS.iter().find(|(a, _)| *a == action).map_or_else(|| action.replace(' ', "_"), |(_, t)| t.to_string())
}

/// Where a generated document came from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Provenance {
    pub provider: String,
    pub request: Request,
    /// The provider's ids (character, tileset, jobs), to find it again on their side.
    #[serde(default)]
    pub ids: Value,
    /// Generations it cost (measured from the balance), if known.
    #[serde(default)]
    pub used: Option<f64>,
    /// Seconds since 1970.
    pub time: u64,
    /// The workspace style it was made under.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// What the automatic checks found wrong with it (see `check`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<String>,
    /// Terrains added to this tileset later, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<Provenance>,
}

impl Provenance {
    pub fn of(s: &Sprite) -> Option<Provenance> {
        s.extra.get(KEY).cloned().and_then(|v| serde_json::from_value(v).ok())
    }
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Record provenance, asset metadata (source, terms, a tag for the mode) and notes on a result.
pub fn stamp(s: &mut Sprite, p: &Provenance) {
    s.extra.insert(KEY.into(), serde_json::to_value(p).expect("provenance serializes"));
    let mut meta = Meta::of(&s.extra);
    if p.provider == "pixellab" {
        meta.source = "PixelLab".into();
        meta.terms = PIXELLAB_TERMS.into();
    }
    meta.add_tag(match &p.request {
        Request::Character { .. } => "character",
        Request::Tileset { .. } => "terrain",
        Request::Image { .. } => "generated",
        Request::Animate { .. } => "animated",
    });
    meta.store(&mut s.extra);
    let note = format!("Generated with {} ({}): {}", p.provider, p.request.mode(), p.request.summary());
    s.extra.insert("notes".into(), Value::String(note));
}

/// One line of the spending log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LedgerEntry {
    pub time: u64,
    pub provider: String,
    pub mode: String,
    /// The document it made (or tried to).
    pub name: String,
    pub estimate: f64,
    /// Measured from the balance before and after; None if it couldn't be read.
    pub used: Option<f64>,
    /// Generations left afterwards.
    pub left: Option<f64>,
    /// Set when the run failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub fn ledger_path(workspace: &Path) -> PathBuf {
    workspace.join(".pixelforge").join("generations.jsonl")
}

pub fn log(workspace: &Path, e: &LedgerEntry) -> Result<()> {
    use std::io::Write;
    let p = ledger_path(workspace);
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(p)?;
    writeln!(f, "{}", serde_json::to_string(e)?)?;
    Ok(())
}

pub fn ledger(workspace: &Path) -> Vec<LedgerEntry> {
    std::fs::read_to_string(ledger_path(workspace))
        .map(|t| t.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
        .unwrap_or_default()
}

/// Generations used since `since` (seconds since 1970), by the ledger.
pub fn spent_since(workspace: &Path, since: u64) -> f64 {
    ledger(workspace).iter().filter(|e| e.time >= since).filter_map(|e| e.used).sum()
}

/// Per-workspace generation settings (`.pixelforge/generate.json`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Runs estimated above this many generations ask first.
    pub confirm_over: f64,
    /// Lock results to the project palette when there is one.
    pub use_project_palette: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { confirm_over: 10.0, use_project_palette: true }
    }
}

impl Settings {
    pub fn path(workspace: &Path) -> PathBuf {
        workspace.join(".pixelforge").join("generate.json")
    }

    pub fn load(workspace: &Path) -> Settings {
        std::fs::read_to_string(Self::path(workspace)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self, workspace: &Path) -> Result<()> {
        crate::save_json(&Self::path(workspace), self)
    }

    /// Does a run with this estimate need the user's OK first?
    pub fn needs_confirm(&self, estimate: f64) -> bool {
        estimate > self.confirm_over
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn character(directions: u8, animations: &[&str], mirror: bool) -> Request {
        Request::Character {
            prompt: "knight".into(),
            size: 32,
            view: VIEWS[0].into(),
            outline: OUTLINES[0].into(),
            detail: DETAILS[1].into(),
            directions,
            animations: animations.iter().map(|s| s.to_string()).collect(),
            frames: 8,
            mirror_east: mirror,
            seed: None,
        }
    }

    #[test]
    fn estimates() {
        // 2 to create a 32 px character, then 1 per direction per animation; east is mirrored.
        assert_eq!(character(4, &["walking", "idle breathing"], true).estimate(), 2.0 + 2.0 * 3.0);
        assert_eq!(character(4, &["walking"], false).estimate(), 2.0 + 4.0);
        assert_eq!(character(8, &["walking"], true).estimate(), 2.0 + 5.0);
        let img = Request::Image { prompt: "chest".into(), width: 32, height: 32, view: VIEWS[1].into(), outline: OUTLINES[0].into(), detail: DETAILS[1].into(), transparent: true, role: None, quality: Quality::Standard, style_from: vec![], seed: None };
        assert_eq!(img.estimate(), 1.0);
        assert!(img.validate().is_ok());
        let mut pro = img.clone();
        if let Request::Image { quality, style_from, .. } = &mut pro {
            *quality = Quality::Pro;
            style_from.push("chest".into());
        }
        assert_eq!(pro.estimate(), 10.0);
        assert!(pro.validate().is_ok());
        assert_eq!(pro_image_cost(48, 48), (10.0, 25));
        assert_eq!(flash_image_cost(32, 96), 5.0);
        let v = serde_json::to_value(&pro).unwrap();
        assert_eq!(v["quality"], "pro");
        assert!(serde_json::to_value(&img).unwrap().get("quality").is_none(), "standard requests stay as they were");
        if let Request::Image { quality, .. } = &mut pro {
            *quality = Quality::Standard;
        }
        assert!(pro.validate().is_err(), "style_from needs a better model");
        assert_eq!(animation_cost(16), 2.0);
    }

    #[test]
    fn validation_and_round_trip() {
        assert!(character(5, &[], true).validate().is_err());
        assert!(character(4, &["dancing"], true).validate().is_err());
        let r = character(4, &["walking"], true);
        assert!(r.validate().is_ok());
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["mode"], "character");
        assert_eq!(serde_json::from_value::<Request>(v).unwrap(), r);
        assert_eq!(animation_tag("idle breathing"), "idle");
        assert_eq!(character_directions(8, true), ["south", "north", "west", "south-west", "north-west"]);
    }

    #[test]
    fn settings_and_ledger() {
        let dir = std::env::temp_dir().join(format!("pixelforge-gen-ledger-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = Settings::load(&dir);
        assert!(!s.needs_confirm(10.0) && s.needs_confirm(10.5));
        Settings { confirm_over: 3.0, ..s }.save(&dir).unwrap();
        assert_eq!(Settings::load(&dir).confirm_over, 3.0);
        for used in [Some(2.0), None, Some(1.5)] {
            log(&dir, &LedgerEntry { time: now(), provider: "pixellab".into(), mode: "image".into(), name: "x".into(), estimate: 1.0, used, left: None, error: None }).unwrap();
        }
        assert_eq!(ledger(&dir).len(), 3);
        assert_eq!(spent_since(&dir, 0), 3.5);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
