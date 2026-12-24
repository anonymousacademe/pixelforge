//! Asset management for a workspace: what every sprite, tileset and map is, where it came
//! from, what uses it, and safe rename / delete that keep the maps' references intact.
//!
//! Tags, status, source and terms live in each document under `"asset"`, so they travel with
//! the file and need no separate database.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::workspace::{self, DocEntry, DocKind};
use crate::{Error, Result, Sprite, Tilemap};

/// Key of the metadata in a document's JSON.
pub const KEY: &str = "asset";
/// Where deleted documents go (inside the workspace; hidden from the scan).
pub const TRASH: &str = ".trash";
/// Suggested statuses, in order of progress.
pub const STATUSES: [&str; 3] = ["placeholder", "draft", "final"];

/// What the user says about an asset. Empty fields are left out of the file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meta {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// placeholder, draft or final (free text is kept).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub status: String,
    /// Where it came from: "hand-drawn", "PixelLab", "pixelize", a URL...
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// License or terms of use, e.g. "PixelLab: no AI training".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub terms: String,
}

impl Meta {
    pub fn is_empty(&self) -> bool {
        *self == Meta::default()
    }

    pub fn of(extra: &serde_json::Map<String, Value>) -> Meta {
        extra.get(KEY).cloned().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
    }

    pub fn store(&self, extra: &mut serde_json::Map<String, Value>) {
        if self.is_empty() {
            extra.remove(KEY);
        } else {
            extra.insert(KEY.into(), serde_json::to_value(self).expect("meta serializes"));
        }
    }

    /// Add a tag (trimmed, lowercase, no duplicates). Returns whether it was new.
    pub fn add_tag(&mut self, tag: &str) -> bool {
        let t = tag.trim().to_lowercase();
        if t.is_empty() || self.tags.contains(&t) {
            return false;
        }
        self.tags.push(t);
        self.tags.sort();
        true
    }

    pub fn remove_tag(&mut self, tag: &str) -> bool {
        let n = self.tags.len();
        self.tags.retain(|t| !t.eq_ignore_ascii_case(tag.trim()));
        n != self.tags.len()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AssetKind {
    Sprite,
    Tileset,
    Map,
}

impl AssetKind {
    pub fn label(self) -> &'static str {
        match self {
            AssetKind::Sprite => "sprite",
            AssetKind::Tileset => "tileset",
            AssetKind::Map => "map",
        }
    }

    pub fn doc_kind(self) -> DocKind {
        if self == AssetKind::Map { DocKind::Map } else { DocKind::Sprite }
    }
}

/// One document in the workspace, as the asset browser shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub kind: AssetKind,
    pub name: String,
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
    pub meta: Meta,
    /// Pixels for sprites and tilesets, cells for maps.
    pub size: (usize, usize),
    pub frames: usize,
    pub animations: Vec<String>,
    pub colors: usize,
    /// Tiles in a tileset; for maps, 0.
    pub tiles: usize,
    /// For maps: the tileset.
    pub tileset: String,
    /// A reference image (not exported to the game).
    pub reference: bool,
    /// Made by pixelize: the source image as stored in its recipe.
    pub pixelized_from: Option<String>,
    /// Made by an AI service: what was asked for (to regenerate or vary it).
    pub generated: Option<crate::generate::Request>,
    pub notes: String,
}

impl Asset {
    pub fn entry(&self) -> DocEntry {
        DocEntry {
            kind: self.kind.doc_kind(),
            name: self.name.clone(),
            path: self.path.clone(),
            modified: self.modified,
            detail: match self.kind {
                AssetKind::Tileset => "tileset".into(),
                AssetKind::Map => self.tileset.clone(),
                AssetKind::Sprite => String::new(),
            },
        }
    }

    /// The source to show: the stored one, else what the file itself says (marked as guessed).
    pub fn source(&self) -> (String, bool) {
        if !self.meta.source.is_empty() {
            return (self.meta.source.clone(), false);
        }
        if self.pixelized_from.is_some() {
            return ("pixelize".into(), true);
        }
        if self.generated.is_some() {
            return ("PixelLab".into(), true);
        }
        if self.notes.to_lowercase().contains("pixellab") {
            return ("PixelLab".into(), true);
        }
        (String::new(), true)
    }

    /// Does `text` (lowercase words) match the name, tags, status, source or kind?
    pub fn matches(&self, text: &str) -> bool {
        let hay = format!(
            "{} {} {} {} {} {}",
            self.name,
            self.kind.label(),
            self.meta.tags.join(" "),
            self.meta.status,
            self.source().0,
            self.meta.terms
        )
        .to_lowercase();
        text.split_whitespace().all(|w| hay.contains(&w.to_lowercase()))
    }
}

/// A map using an asset.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Use {
    pub map: String,
    /// "tileset", "npc \"elder\"", "encounter \"tall grass\"", "door \"to field\""...
    pub what: String,
}

/// A broken reference found while indexing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub map: String,
    pub message: String,
}

#[derive(Clone, Debug, Default)]
pub struct Index {
    pub assets: Vec<Asset>,
    /// Asset name → the maps that use it (sprites and tilesets by sprite name, maps by map name).
    pub uses: BTreeMap<(AssetKind, String), Vec<Use>>,
    pub problems: Vec<Problem>,
}

impl Index {
    pub fn get(&self, kind: AssetKind, name: &str) -> Option<&Asset> {
        self.assets.iter().find(|a| a.kind == kind && a.name == name)
    }

    pub fn uses_of(&self, a: &Asset) -> &[Use] {
        self.uses.get(&(a.kind, a.name.clone())).map_or(&[], Vec::as_slice)
    }

    /// Every tag in the workspace, sorted.
    pub fn tags(&self) -> Vec<String> {
        self.assets.iter().flat_map(|a| a.meta.tags.iter().cloned()).collect::<BTreeSet<_>>().into_iter().collect()
    }

    /// Every stored or guessed source, sorted.
    pub fn sources(&self) -> Vec<String> {
        self.assets.iter().map(|a| a.source().0).filter(|s| !s.is_empty()).collect::<BTreeSet<_>>().into_iter().collect()
    }
}

/// Marker properties that name another asset: (property, is a list, what it names).
fn marker_refs(k: &Value) -> Vec<(AssetKind, String, String)> {
    let kind = k["type"].as_str().unwrap_or("");
    let name = k["name"].as_str().unwrap_or("?");
    let label = format!("{kind} \"{name}\"");
    let prop = |key: &str| k["props"][key].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let mut out = Vec::new();
    if let Some(sp) = prop("sprite") {
        out.push((AssetKind::Sprite, sp, label.clone()));
    }
    if kind == "encounter"
        && let Some(list) = prop("enemies")
    {
        for e in list.split(',').map(str::trim).filter(|e| !e.is_empty()) {
            out.push((AssetKind::Sprite, e.to_string(), label.clone()));
        }
    }
    if matches!(kind, "door" | "warp")
        && let Some(to) = prop("to_map")
    {
        out.push((AssetKind::Map, to, label));
    }
    out
}

fn str_of(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

/// Read one document's JSON into an [`Asset`] (without decoding its pixels).
fn read_asset(e: &DocEntry) -> Option<(Asset, Value)> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&e.path).ok()?).ok()?;
    let meta = v.get(KEY).cloned().and_then(|m| serde_json::from_value(m).ok()).unwrap_or_default();
    let asset = match e.kind {
        DocKind::Sprite => {
            let (w, h) = (v["width"].as_u64().unwrap_or(0) as usize, v["height"].as_u64().unwrap_or(0) as usize);
            let tiles = match v["tile_size"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect::<Vec<_>>()) {
                Some(t) if t.len() == 2 && t[0] > 0 && t[1] > 0 => (w / t[0] as usize) * (h / t[1] as usize),
                _ => 0,
            };
            let mut animations: Vec<String> = v["tags"]
                .as_array()
                .map(|a| a.iter().map(|t| str_of(&t["name"])).filter(|n| !n.is_empty()).collect())
                .unwrap_or_default();
            animations.dedup();
            Asset {
                kind: if v["tile_size"].is_array() { AssetKind::Tileset } else { AssetKind::Sprite },
                name: e.name.clone(),
                path: e.path.clone(),
                modified: e.modified,
                meta,
                size: (w, h),
                frames: v["durations"].as_array().map_or(1, Vec::len).max(1),
                animations,
                colors: v["palette"].as_array().map_or(0, Vec::len),
                tiles,
                tileset: String::new(),
                reference: v["reference"] == true,
                pixelized_from: v[crate::pixelize::recipe::KEY]["source"].as_str().map(str::to_string),
                generated: serde_json::from_value(v[crate::generate::KEY]["request"].clone()).ok(),
                notes: str_of(&v["notes"]),
            }
        }
        DocKind::Map => Asset {
            kind: AssetKind::Map,
            name: e.name.clone(),
            path: e.path.clone(),
            modified: e.modified,
            meta,
            size: (v["cols"].as_u64().unwrap_or(0) as usize, v["rows"].as_u64().unwrap_or(0) as usize),
            frames: 1 + v["levels"].as_array().map_or(0, Vec::len),
            animations: vec![],
            colors: 0,
            tiles: 0,
            tileset: str_of(&v["tileset"]),
            reference: false,
            pixelized_from: None,
            generated: None,
            notes: str_of(&v["notes"]),
        },
    };
    Some((asset, v))
}

/// Index every document in `dir`: metadata, who uses what, and broken references.
pub fn index(dir: &Path) -> Index {
    let mut idx = Index::default();
    let mut maps = Vec::new();
    for e in workspace::scan(dir) {
        if let Some((a, v)) = read_asset(&e) {
            if a.kind == AssetKind::Map {
                maps.push((a.name.clone(), v));
            }
            idx.assets.push(a);
        }
    }
    let sprites: BTreeSet<&str> = idx.assets.iter().filter(|a| a.kind != AssetKind::Map).map(|a| a.name.as_str()).collect();
    let tilesets: BTreeSet<&str> = idx.assets.iter().filter(|a| a.kind == AssetKind::Tileset).map(|a| a.name.as_str()).collect();
    let map_names: BTreeSet<&str> = maps.iter().map(|(n, _)| n.as_str()).collect();
    let mut uses: BTreeMap<(AssetKind, String), Vec<Use>> = BTreeMap::new();
    let mut problems = Vec::new();
    for (map, v) in &maps {
        let ts = str_of(&v["tileset"]);
        if tilesets.contains(ts.as_str()) {
            uses.entry((AssetKind::Tileset, ts)).or_default().push(Use { map: map.clone(), what: "tileset".into() });
        } else {
            problems.push(Problem { map: map.clone(), message: format!("tileset {ts} not found") });
        }
        for k in v["markers"].as_array().into_iter().flatten() {
            for (kind, name, what) in marker_refs(k) {
                let (found, key_kind) = match kind {
                    AssetKind::Map => (map_names.contains(name.as_str()), AssetKind::Map),
                    _ if tilesets.contains(name.as_str()) => (true, AssetKind::Tileset),
                    _ => (sprites.contains(name.as_str()), AssetKind::Sprite),
                };
                if found {
                    uses.entry((key_kind, name)).or_default().push(Use { map: map.clone(), what });
                } else {
                    let noun = if kind == AssetKind::Map { "map" } else { "sprite" };
                    problems.push(Problem { map: map.clone(), message: format!("{what}: {noun} {name} not found") });
                }
            }
        }
    }
    for list in uses.values_mut() {
        list.sort();
        list.dedup();
    }
    idx.uses = uses;
    idx.problems = problems;
    idx
}

fn doc_path(dir: &Path, kind: AssetKind, name: &str) -> PathBuf {
    match kind {
        AssetKind::Map => dir.join("maps").join(format!("{name}.json")),
        _ => workspace::sprite_path(dir, name),
    }
}

/// Find a document by name: a sprite or tileset first, then a map (only maps if `map`).
pub fn find(dir: &Path, name: &str, map: bool) -> Result<(AssetKind, PathBuf)> {
    let idx_kind = |p: &Path| -> AssetKind {
        let tileset = std::fs::read_to_string(p).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).is_some_and(|v| v["tile_size"].is_array());
        if tileset { AssetKind::Tileset } else { AssetKind::Sprite }
    };
    let sp = workspace::sprite_path(dir, name);
    let mp = doc_path(dir, AssetKind::Map, name);
    if !map && sp.is_file() {
        return Ok((idx_kind(&sp), sp));
    }
    if mp.is_file() {
        return Ok((AssetKind::Map, mp));
    }
    Err(Error::Invalid(format!("no {} named {name}", if map { "map" } else { "sprite or map" })))
}

/// Read, change and write a document's metadata.
pub fn update_meta(dir: &Path, kind: AssetKind, name: &str, f: impl FnOnce(&mut Meta)) -> Result<Meta> {
    let path = doc_path(dir, kind, name);
    if kind == AssetKind::Map {
        let mut m = Tilemap::load(&path)?;
        let mut meta = Meta::of(&m.extra);
        f(&mut meta);
        meta.store(&mut m.extra);
        m.save(&path)?;
        Ok(meta)
    } else {
        let mut s = Sprite::load(&path)?;
        let mut meta = Meta::of(&s.extra);
        f(&mut meta);
        meta.store(&mut s.extra);
        s.save(&path)?;
        Ok(meta)
    }
}

/// A name that works as a file name and in marker properties.
pub fn check_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ' ' | '.'))
        && !name.contains(',')
        && name.trim() == name;
    if ok { Ok(()) } else { Err(Error::Invalid(format!("\"{name}\" can't be a name: use letters, digits, spaces, - _ or ."))) }
}

/// Rewrite references to `old` in one map. Returns how many were changed.
fn rename_in_map(m: &mut Tilemap, kind: AssetKind, old: &str, new: &str) -> usize {
    let mut n = 0;
    if kind == AssetKind::Tileset && m.tileset == old {
        m.tileset = new.to_string();
        n += 1;
    }
    for k in &mut m.markers {
        let ty = k["type"].as_str().unwrap_or("").to_string();
        let Some(props) = k.get_mut("props").and_then(Value::as_object_mut) else { continue };
        let mut set = |key: &str, props: &mut serde_json::Map<String, Value>| {
            if props.get(key).and_then(Value::as_str).map(str::trim) == Some(old) {
                props.insert(key.into(), Value::String(new.into()));
                n += 1;
            }
        };
        match kind {
            AssetKind::Map => {
                if matches!(ty.as_str(), "door" | "warp") {
                    set("to_map", props);
                }
            }
            _ => {
                set("sprite", props);
                if ty == "encounter"
                    && let Some(list) = props.get("enemies").and_then(Value::as_str)
                {
                    let parts: Vec<&str> = list.split(',').map(str::trim).collect();
                    if parts.contains(&old) {
                        let joined = parts.iter().map(|p| if *p == old { new } else { p }).collect::<Vec<_>>().join(", ");
                        props.insert("enemies".into(), Value::String(joined));
                        n += 1;
                    }
                }
            }
        }
    }
    n
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RenameReport {
    /// Maps whose references were updated, with how many each.
    pub maps: Vec<(String, usize)>,
}

/// Rename a document and update every map that refers to it.
pub fn rename(dir: &Path, kind: AssetKind, old: &str, new: &str) -> Result<RenameReport> {
    check_name(new)?;
    let from = doc_path(dir, kind, old);
    let to = doc_path(dir, kind, new);
    if !from.is_file() {
        return Err(Error::Invalid(format!("no {} named {old}", kind.label())));
    }
    if to.exists() && old != new {
        return Err(Error::Invalid(format!("{} already exists", to.display())));
    }
    if old == new {
        return Ok(RenameReport::default());
    }
    if kind == AssetKind::Map {
        let mut m = Tilemap::load(&from)?;
        m.name = new.into();
        m.save(&to)?;
    } else {
        let mut s = Sprite::load(&from)?;
        s.name = new.into();
        s.save(&to)?;
    }
    std::fs::remove_file(&from)?;
    let mut report = RenameReport::default();
    for e in workspace::scan(dir).into_iter().filter(|e| e.kind == DocKind::Map) {
        let mut m = Tilemap::load(&e.path)?;
        let n = rename_in_map(&mut m, kind, old, new);
        if n > 0 {
            m.save(&e.path)?;
            report.maps.push((e.name.clone(), n));
        }
    }
    Ok(report)
}

/// Move a document to the workspace's `.trash/` folder (it can be moved back by hand).
/// Refuses if a map uses it, unless `force`.
pub fn delete(dir: &Path, kind: AssetKind, name: &str, force: bool) -> Result<PathBuf> {
    let from = doc_path(dir, kind, name);
    if !from.is_file() {
        return Err(Error::Invalid(format!("no {} named {name}", kind.label())));
    }
    if !force {
        let idx = index(dir);
        if let Some(a) = idx.get(kind, name) {
            let uses = idx.uses_of(a);
            if !uses.is_empty() {
                let list: Vec<String> = uses.iter().map(|u| format!("{} ({})", u.map, u.what)).collect();
                return Err(Error::Invalid(format!("{name} is used by {}", list.join(", "))));
            }
        }
    }
    let sub = if kind == AssetKind::Map { "maps" } else { "" };
    let trash = dir.join(TRASH).join(sub);
    std::fs::create_dir_all(&trash)?;
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut to = trash.join(format!("{name}.json"));
    if to.exists() {
        to = trash.join(format!("{name}.{stamp}.json"));
    }
    std::fs::rename(&from, &to)?;
    Ok(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_tidy() {
        let mut m = Meta::default();
        assert!(m.add_tag(" Enemy "));
        assert!(!m.add_tag("enemy"));
        assert!(m.add_tag("field"));
        assert_eq!(m.tags, ["enemy", "field"]);
        assert!(m.remove_tag("ENEMY"));
        assert_eq!(m.tags, ["field"]);
        let mut extra = serde_json::Map::new();
        Meta::default().store(&mut extra);
        assert!(extra.is_empty(), "empty metadata leaves the file alone");
        m.store(&mut extra);
        assert_eq!(Meta::of(&extra), m);
    }

    #[test]
    fn names() {
        assert!(check_name("old chest 2").is_ok());
        assert!(check_name("bat-a_1.v2").is_ok());
        for bad in ["", " x", "a,b", "../x", ".hidden", "a/b"] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
    }
}
