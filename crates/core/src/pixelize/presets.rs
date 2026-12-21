//! Named palettes, size presets for the demo RPG, and the project palette and material ramps
//! kept in `.pixelforge/project.json` (`"palette"` as in the Python version, plus `"ramps"`).

use std::path::Path;

use serde_json::{Map, Value};

use super::pipeline::{Outline, PixelizeOptions, Ramp, SourceKind, Target};
use crate::color::{Rgba, parse_hex, to_hex};
use crate::palette::{load_project, save_project};
use crate::{Error, Result};

/// The Python version's palette presets.
pub const PALETTES: &[(&str, &[&str])] = &[
    ("pico-8", &["#000000", "#1d2b53", "#7e2553", "#008751", "#ab5236", "#5f574f", "#c2c3c7", "#fff1e8", "#ff004d", "#ffa300", "#ffec27", "#00e436", "#29adff", "#83769c", "#ff77a8", "#ffccaa"]),
    ("sweetie-16", &["#1a1c2c", "#5d275d", "#b13e53", "#ef7d57", "#ffcd75", "#a7f070", "#38b764", "#257179", "#29366f", "#3b5dc9", "#41a6f6", "#73eff7", "#f4f4f4", "#94b0c2", "#566c86", "#333c57"]),
    (
        "endesga-32",
        &[
            "#be4a2f", "#d77643", "#ead4aa", "#e4a672", "#b86f50", "#733e39", "#3e2731", "#a22633", "#e43b44", "#f77622", "#feae34", "#fee761", "#63c74d", "#3e8948", "#265c42", "#193c3e", "#124e89",
            "#0099db", "#2ce8f5", "#ffffff", "#c0cbdc", "#8b9bb4", "#5a6988", "#3a4466", "#262b44", "#181425", "#ff0044", "#68386c", "#b55088", "#f6757a", "#e8b796", "#c28569",
        ],
    ),
    ("gameboy", &["#0f380f", "#306230", "#8bac0f", "#9bbc0f"]),
    ("1bit", &["#000000", "#ffffff"]),
];

pub fn named_palette(name: &str) -> Option<Vec<Rgba>> {
    PALETTES.iter().find(|(n, _)| *n == name).map(|(_, c)| c.iter().map(|h| parse_hex(h).unwrap()).collect())
}

/// Hex colours separated by commas or spaces.
pub fn parse_colors(s: &str) -> Result<Vec<Rgba>> {
    s.split([',', ' ']).filter(|t| !t.is_empty()).map(parse_hex).collect()
}

/// Size presets for a turn-based RPG on 16 px tiles: (name, what it is for).
pub const SIZE_PRESETS: &[(&str, &str)] = &[
    ("tile16", "16x16 terrain tile, edge to edge, texture"),
    ("tile32", "32x32 tile, edge to edge, texture"),
    ("char16", "16x16 character, outlined"),
    ("char16x24", "16x24 character, outlined"),
    ("char32", "32x32 character, outlined"),
    ("item16", "16x16 item or prop, outlined"),
    ("portrait48", "48x48 dialogue portrait"),
    ("portrait64", "64x64 dialogue portrait"),
];

/// Apply a size preset to options (source kind, target, margin, outline).
pub fn apply_preset(name: &str, o: &mut PixelizeOptions) -> Result<()> {
    let sprite = |o: &mut PixelizeOptions, w: usize, h: usize, outline: bool| {
        o.target = Target::Fit { w, h };
        o.margin = 1;
        if o.source == SourceKind::Texture {
            o.source = SourceKind::Illustration;
        }
        if outline {
            o.outline = Outline::Darkest;
        }
    };
    match name {
        "tile16" | "tile32" => {
            let s = if name == "tile16" { 16 } else { 32 };
            o.source = SourceKind::Texture;
            o.target = Target::Exact { w: s, h: s };
            o.margin = 0;
            o.outline = Outline::None;
        }
        "char16" | "item16" => sprite(o, 16, 16, true),
        "char16x24" => sprite(o, 16, 24, true),
        "char32" => sprite(o, 32, 32, true),
        "portrait48" => sprite(o, 48, 48, false),
        "portrait64" => sprite(o, 64, 64, false),
        _ => {
            let names: Vec<&str> = SIZE_PRESETS.iter().map(|p| p.0).collect();
            return Err(Error::Invalid(format!("unknown preset {name:?}; presets: {}", names.join(", "))));
        }
    }
    Ok(())
}

/// The project palette, if one is set.
pub fn project_palette(workspace: &Path) -> Result<Option<Vec<Rgba>>> {
    let data = load_project(workspace)?;
    match data.get("palette").and_then(Value::as_array) {
        Some(a) if !a.is_empty() => Ok(Some(a.iter().filter_map(Value::as_str).map(parse_hex).collect::<Result<_>>()?)),
        _ => Ok(None),
    }
}

/// Set the project palette (lower-case hex, like Python's `set_project_palette`), keeping the
/// other project settings.
pub fn set_project_palette(workspace: &Path, colors: &[Rgba]) -> Result<()> {
    let mut data = load_project(workspace)?;
    let obj = data.as_object_mut().ok_or_else(|| Error::Invalid("project.json is not an object".into()))?;
    obj.insert("palette".into(), Value::Array(colors.iter().map(|&c| Value::String(to_hex(c))).collect()));
    save_project(workspace, &data)
}

/// Named material ramps: `"ramps": {"grass": {"colors": [...], "weights": [...]}}` (a plain list of
/// colours is accepted too).
pub fn project_ramps(workspace: &Path) -> Result<Vec<Ramp>> {
    let data = load_project(workspace)?;
    let Some(r) = data.get("ramps").and_then(Value::as_object) else { return Ok(vec![]) };
    r.iter()
        .map(|(name, v)| {
            let (cols, weights) = match v {
                Value::Array(a) => (a.clone(), vec![]),
                Value::Object(o) => (
                    o.get("colors").and_then(Value::as_array).cloned().unwrap_or_default(),
                    o.get("weights").and_then(Value::as_array).map(|w| w.iter().filter_map(Value::as_f64).map(|v| v as f32).collect()).unwrap_or_default(),
                ),
                _ => (vec![], vec![]),
            };
            let colors = cols.iter().filter_map(Value::as_str).map(parse_hex).collect::<Result<_>>()?;
            Ok(Ramp { name: name.clone(), colors, weights })
        })
        .collect()
}

/// Add or replace one named ramp.
pub fn set_project_ramp(workspace: &Path, ramp: &Ramp) -> Result<()> {
    let mut data = load_project(workspace)?;
    let obj = data.as_object_mut().ok_or_else(|| Error::Invalid("project.json is not an object".into()))?;
    let ramps = obj.entry("ramps").or_insert_with(|| Value::Object(Map::new()));
    let Some(ramps) = ramps.as_object_mut() else { return Err(Error::Invalid("project.json \"ramps\" is not an object".into())) };
    let mut r = Map::new();
    r.insert("colors".into(), Value::Array(ramp.colors.iter().map(|&c| Value::String(to_hex(c))).collect()));
    if !ramp.weights.is_empty() {
        r.insert("weights".into(), Value::Array(ramp.weights.iter().map(|&w| serde_json::json!(w)).collect()));
    }
    ramps.insert(ramp.name.clone(), Value::Object(r));
    save_project(workspace, &data)
}

/// `name=#a,#b,#c` or `name=#a,#b,#c:2,5,2` (weights).
pub fn parse_ramp(s: &str) -> Result<Ramp> {
    let (name, rest) = s.split_once('=').ok_or_else(|| Error::Invalid(format!("ramp {s:?}: use name=#a,#b,#c[:w1,w2,w3]")))?;
    let (cols, w) = rest.split_once(':').unwrap_or((rest, ""));
    let weights = w
        .split(',')
        .filter(|t| !t.is_empty())
        .map(|t| t.trim().parse::<f32>().map_err(|_| Error::Invalid(format!("ramp {name}: bad weight {t:?}"))))
        .collect::<Result<Vec<f32>>>()?;
    let colors = parse_colors(cols)?;
    if !weights.is_empty() && weights.len() != colors.len() {
        return Err(Error::Invalid(format!("ramp {name}: {} colours but {} weights", colors.len(), weights.len())));
    }
    Ok(Ramp { name: name.into(), colors, weights })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_palette_and_ramps_round_trip() {
        let dir = std::env::temp_dir().join(format!("pf-presets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(project_palette(&dir).unwrap(), None);
        set_project_palette(&dir, &named_palette("gameboy").unwrap()).unwrap();
        let ramp = parse_ramp("grass=#265c42,#3e8948,#63c74d:2,5,2").unwrap();
        set_project_ramp(&dir, &ramp).unwrap();
        assert_eq!(project_palette(&dir).unwrap().unwrap().len(), 4);
        assert_eq!(project_ramps(&dir).unwrap(), vec![ramp]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn presets() {
        let mut o = PixelizeOptions::default();
        apply_preset("tile16", &mut o).unwrap();
        assert_eq!(o.target, Target::Exact { w: 16, h: 16 });
        apply_preset("char16x24", &mut o).unwrap();
        assert_eq!(o.target, Target::Fit { w: 16, h: 24 });
        assert!(apply_preset("nope", &mut o).is_err());
        assert!(parse_ramp("x=#000,#fff:1").is_err());
    }
}
