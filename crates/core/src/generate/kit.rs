//! Asset lists ("kits"): what a game needs, one asset per line, in plain words, generated as one
//! batch under the workspace's style. Lines look like
//!
//! ```text
//! # comments and blank lines are ignored
//! character hero anims=walk,idle: young farmer in a straw hat and blue overalls
//! prop barrel scale=0.75: small oak barrel with iron hoops
//! building cottage: small cottage with a thatched roof
//! tileset ground terrain=water: short meadow grass / clear pond water
//! terrain ground path walkable: packed dirt footpath
//! animate hen_peck from=hen tag=peck frames=8: pecks at the ground twice
//! ```
//!
//! `kind name [options]: description`. Options are `key=value` or single words:
//! - prop, building, item, creature: an image of that kind. The style adds the kind's words
//!   ("a single isolated object, no ground", ...) and sizes it by `scale=`, in character frames:
//!   `scale=0.5` is half a character, `scale=3x2.5` a building three wide. Defaults: prop 1,
//!   building 3, item 0.5, creature 0.75. `size=` sets pixels instead.
//! - image: any image, sized by `size=32` or `size=48x32` (default: the style's image size),
//!   `opaque` keeps a background
//! - character: `size=32`, `dirs=4|8`, `anims=walk,idle,run,...` (default walk,idle),
//!   `frames=8`, `nomirror`
//! - tileset: `terrain=name` (required); the description is `base / painted`; `walkable` (the
//!   painted terrain can be walked on), `solid` (the base blocks)
//! - terrain: `terrain <tileset> <terrain name> [walkable]: <painted description>` adds an
//!   auto-tiling terrain to a tileset made earlier, on the same base
//! - platform: side-view ground for a platformer, `platform ground: stone bricks / grass` (the
//!   platform body, then an optional top surface); `terrain=` names it (default ground), the
//!   rest of the map is transparent sky
//! - animate: `from=sprite` (required), `tag=idle`, `frames=8`, `pose=idle_right` starts from
//!   the first frame of that animation instead of `frame=`
//! - character `dirs=2` faces left and right only (side-view games)
//! - images and tilesets: `pro` uses PixelLab's better model (images: a set of candidates to pick
//!   from, 10–25 generations; tilesets: 15), `flash` one better image (5–9). `style=a,b` copies the
//!   look of assets already in the workspace (needs pro or flash).

use super::{CHARACTER_ANIMATIONS, Quality, Request, style::Style};
use crate::{Error, Result};

/// One asset to make.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// 1-based line in the list.
    pub line: usize,
    /// The document it makes (for `terrain`, the tileset it adds to).
    pub name: String,
    pub request: Request,
}

fn template(anim: &str) -> Option<&'static str> {
    let a = anim.trim();
    CHARACTER_ANIMATIONS.iter().find(|(t, tag)| *t == a || *tag == a).map(|(t, _)| *t)
}

/// Parse an asset list. Errors name the line.
pub fn parse(text: &str, style: &Style) -> Result<Vec<Entry>> {
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = i + 1;
        let l = raw.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let err = |m: String| Error::Invalid(format!("line {line}: {m}"));
        let (head, desc) = l.split_once(':').ok_or_else(|| err("expected `kind name [options]: description`".into()))?;
        let desc = desc.trim().to_string();
        let mut words = head.split_whitespace();
        let kind = words.next().unwrap_or_default().to_lowercase();
        let mut positional = Vec::new();
        let mut opts = std::collections::HashMap::new();
        for w in words {
            match w.split_once('=') {
                Some((k, v)) => {
                    opts.insert(k.to_lowercase(), v.to_string());
                }
                None => positional.push(w.to_string()),
            }
        }
        let name = positional.first().cloned().ok_or_else(|| err("missing the asset's name".into()))?;
        let flag = |f: &str| positional.iter().skip(1).any(|p| p.eq_ignore_ascii_case(f));
        let num = |k: &str, d: u32| -> Result<u32> { opts.get(k).map_or(Ok(d), |v| v.parse().map_err(|_| err(format!("{k} must be a number")))) };
        let seed = opts.get("seed").and_then(|s| s.parse().ok());
        let quality = match (flag("pro"), flag("flash")) {
            (true, true) => return Err(err("pick one of pro and flash".into())),
            (true, _) => Quality::Pro,
            (_, true) => Quality::Flash,
            _ => Quality::Standard,
        };
        let style_from: Vec<String> = opts.get("style").map(|v| v.split(',').map(str::trim).filter(|n| !n.is_empty()).map(str::to_string).collect()).unwrap_or_default();
        if !style_from.is_empty() && !["image", "prop", "building", "item", "creature", "tileset", "terrain", "platform"].contains(&kind.as_str()) {
            return Err(err("style= only works on images and tilesets".into()));
        }
        if !quality.is_standard() && !["image", "prop", "building", "item", "creature", "tileset", "terrain", "platform"].contains(&kind.as_str()) {
            return Err(err("pro and flash only work on images and tilesets".into()));
        }
        let request = match kind.as_str() {
            "image" | "prop" | "building" | "item" | "creature" => {
                let role = (kind != "image").then(|| kind.clone());
                let r = role.as_deref().and_then(|n| style.role(n));
                let scale = match opts.get("scale") {
                    None => r.as_ref().map(|r| (r.scale, r.scale)),
                    Some(v) => {
                        let f = |t: &str| t.parse::<f64>().ok().filter(|x| *x > 0.0).ok_or_else(|| err(format!("bad scale {v:?}: a number like 0.5, or WxH like 1x1.5")));
                        Some(match v.split_once(['x', 'X']) {
                            Some((a, b)) => (f(a)?, f(b)?),
                            None => (f(v)?, f(v)?),
                        })
                    }
                };
                // A side-view game sees everything from the side, buildings too.
                let view = if style.view == "side" { style.view.clone() } else { r.as_ref().map(|r| r.view.clone()).filter(|v| !v.is_empty()).unwrap_or_else(|| style.view.clone()) };
                let (width, height) = match opts.get("size") {
                    None => scale.map_or((style.image, style.image), |sc| style.size_for(sc)),
                    Some(s) => match s.split_once(['x', 'X']) {
                        Some((w, h)) => (w.parse().map_err(|_| err("bad size".into()))?, h.parse().map_err(|_| err("bad size".into()))?),
                        None => {
                            let n = s.parse().map_err(|_| err("bad size".into()))?;
                            (n, n)
                        }
                    },
                };
                Request::Image { prompt: desc, width, height, view, outline: style.outline.clone(), detail: style.detail.clone(), transparent: !flag("opaque"), role, quality, style_from, seed }
            }
            "character" => {
                let anims = opts.get("anims").map_or("walk,idle", String::as_str);
                let animations = anims
                    .split(',')
                    .filter(|a| !a.trim().is_empty())
                    .map(|a| template(a).map(str::to_string).ok_or_else(|| err(format!("unknown animation {a:?}; try walk, idle, run, sprint, punch, kick"))))
                    .collect::<Result<Vec<_>>>()?;
                Request::Character {
                    prompt: desc,
                    size: num("size", style.character)?,
                    view: style.view.clone(),
                    outline: style.outline.clone(),
                    detail: style.detail.clone(),
                    directions: num("dirs", 4)? as u8,
                    animations,
                    frames: num("frames", 8)?,
                    mirror_east: !flag("nomirror"),
                    seed,
                }
            }
            "tileset" => {
                let (base, painted) = desc.split_once('/').ok_or_else(|| err("describe the tileset as `base / painted`".into()))?;
                let terrain_name = opts.get("terrain").cloned().ok_or_else(|| err("name the painted terrain with terrain=...".into()))?;
                Request::Tileset {
                    base: base.trim().into(),
                    painted: painted.trim().into(),
                    terrain_name,
                    tile: style.tile,
                    base_walkable: !flag("solid"),
                    painted_walkable: flag("walkable"),
                    into: None,
                    side: false,
                    quality,
                    style_from,
                    seed,
                }
            }
            "platform" => {
                let (body, top) = desc.split_once('/').map_or((desc.as_str(), ""), |(b, t)| (b.trim(), t.trim()));
                Request::Tileset {
                    base: top.into(),
                    painted: body.into(),
                    terrain_name: opts.get("terrain").cloned().unwrap_or_else(|| "ground".into()),
                    tile: num("tile", style.tile)?,
                    base_walkable: true,
                    painted_walkable: false,
                    into: None,
                    side: true,
                    quality,
                    style_from,
                    seed,
                }
            }
            "terrain" => {
                let terrain_name = positional.get(1).cloned().ok_or_else(|| err("expected `terrain <tileset> <terrain name>: description`".into()))?;
                Request::Tileset { base: String::new(), painted: desc, terrain_name, tile: style.tile, base_walkable: true, painted_walkable: flag("walkable"), into: Some(name.clone()), side: false, quality, style_from, seed }
            }
            "animate" => {
                let sprite = opts.get("from").cloned().ok_or_else(|| err("say which sprite to animate with from=...".into()))?;
                Request::Animate { sprite, frame: num("frame", 0)? as usize, pose: opts.get("pose").cloned(), motion: desc, tag: opts.get("tag").cloned().unwrap_or_else(|| "idle".into()), frames: num("frames", 8)?, seed }
            }
            k => return Err(err(format!("unknown kind {k:?}: use character, prop, building, item, creature, image, tileset, terrain, platform or animate"))),
        };
        crate::assets::check_name(&name).map_err(|e| err(e.to_string()))?;
        request.validate().map_err(|e| err(e.to_string()))?;
        out.push(Entry { line, name, request });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_kind() {
        let style = Style { tile: 16, character: 48, image: 24, ..Style::default() };
        let text = "# village\n\ncharacter hero anims=walk,idle: farmer in a straw hat\n\
                    character cat anims=walking dirs=8 nomirror: ginger cat\n\
                    image barrel: oak barrel\nimage cart size=48x32 opaque: hay cart\n\
                    tileset ground terrain=water: short grass / pond water\n\
                    terrain ground path walkable: dirt path\n\
                    animate hen_peck from=hen tag=peck frames=4: pecks at the ground\n";
        let e = parse(text, &style).unwrap();
        assert_eq!(e.len(), 7);
        assert!(matches!(&e[0].request, Request::Character { size: 48, animations, .. } if animations == &["walking", "idle breathing"]));
        assert!(matches!(&e[1].request, Request::Character { directions: 8, mirror_east: false, .. }));
        assert!(matches!(&e[2].request, Request::Image { width: 24, height: 24, transparent: true, .. }));
        assert!(matches!(&e[3].request, Request::Image { width: 48, height: 32, transparent: false, .. }));
        assert!(matches!(&e[4].request, Request::Tileset { base, painted, painted_walkable: false, into: None, .. } if base == "short grass" && painted == "pond water"));
        assert!(matches!(&e[5].request, Request::Tileset { terrain_name, painted_walkable: true, into: Some(t), .. } if terrain_name == "path" && t == "ground"));
        assert_eq!(e[5].name, "ground");
        assert!(matches!(&e[6].request, Request::Animate { sprite, tag, frames: 4, .. } if sprite == "hen" && tag == "peck"));
        assert_eq!(e[6].line, 9);
    }

    #[test]
    fn roles_size_and_word_images() {
        let style = Style { character: 32, ..Style::default() };
        let e = parse("creature hen scale=0.5: white hen\nbuilding cottage: thatched cottage\nprop lamp scale=0.75x1.5: lamp post\nitem coin: gold coin\nprop crate size=24: crate", &style).unwrap();
        let size = |i: usize| match &e[i].request {
            Request::Image { width, height, .. } => (*width, *height),
            _ => unreachable!(),
        };
        assert_eq!(size(0), (16, 16));
        assert_eq!(size(1), (96, 96), "buildings default to 3 characters");
        assert_eq!(size(2), (32, 48), "a side under 32 grows to 32 when the other is bigger");
        assert_eq!(size(3), (16, 16));
        assert_eq!(size(4), (24, 24));
        assert!(matches!(&e[1].request, Request::Image { role: Some(r), view, .. } if r == "building" && view == "high top-down"));
        let sent = style.apply(&e[0].request);
        assert!(matches!(&sent, Request::Image { prompt, .. } if prompt.starts_with("white hen, a single animal")), "{sent:?}");
        // A style can override a role.
        let mut custom = style.clone();
        custom.roles.insert("prop".into(), crate::generate::style::Role { words: "tiny".into(), view: String::new(), scale: 2.0 });
        let e = parse("prop rock: rock", &custom).unwrap();
        assert!(matches!(&e[0].request, Request::Image { width: 64, .. }));
        assert!(matches!(custom.apply(&e[0].request), Request::Image { prompt, .. } if prompt == "rock, tiny"));
    }

    #[test]
    fn pro_flash_and_style_references() {
        let s = Style::default();
        let e = parse("prop bones pro style=chest,altar: bones\nitem key flash style=chest: key\ntileset g pro style=altar terrain=lava: floor / lava\nprop rock: rock", &s).unwrap();
        assert!(matches!(&e[0].request, Request::Image { quality: Quality::Pro, style_from, .. } if style_from == &["chest", "altar"]));
        assert!(matches!(&e[1].request, Request::Image { quality: Quality::Flash, .. }));
        assert!(matches!(&e[2].request, Request::Tileset { quality: Quality::Pro, style_from, .. } if style_from == &["altar"]));
        assert!(matches!(&e[3].request, Request::Image { quality: Quality::Standard, .. }));
        assert_eq!(e[0].request.estimate(), 10.0);
        assert_eq!(e[2].request.estimate(), 15.0);
        assert!(parse("prop rock style=chest: rock", &s).unwrap_err().to_string().contains("needs flash or pro"));
        assert!(parse("tileset g flash terrain=x: a / b", &s).is_err());
        assert!(parse("character c pro: knight", &s).is_err());
    }

    #[test]
    fn side_view_platforms_characters_and_poses() {
        let s = Style { view: "side".into(), ..Style::default() };
        let e = parse("platform ground: stone bricks / grass\nplatform crates terrain=box pro style=hero: wooden crates\ncharacter hero dirs=2 anims=walk,run: knight\nanimate hero_jump from=hero pose=idle_right tag=jump: jumps\nbuilding hut: hut", &s).unwrap();
        assert!(matches!(&e[0].request, Request::Tileset { side: true, base, painted, terrain_name, painted_walkable: false, .. } if base == "grass" && painted == "stone bricks" && terrain_name == "ground"));
        assert!(matches!(&e[1].request, Request::Tileset { side: true, base, quality: Quality::Pro, .. } if base.is_empty()));
        assert_eq!(e[1].request.summary(), "wooden crates platforms");
        assert!(matches!(&e[2].request, Request::Character { directions: 2, .. }));
        assert_eq!(e[2].request.estimate(), 2.0 + 2.0, "west only, east mirrored, for two animations");
        assert!(matches!(&e[3].request, Request::Animate { pose: Some(p), .. } if p == "idle_right"));
        assert!(matches!(&e[4].request, Request::Image { view, .. } if view == "side"));
    }

    #[test]
    fn errors_name_the_line() {
        let s = Style::default();
        assert!(parse("image barrel oak barrel", &s).unwrap_err().to_string().contains("line 1"));
        assert!(parse("\nwidget x: y", &s).unwrap_err().to_string().contains("line 2: unknown kind"));
        assert!(parse("character a anims=dance: b", &s).unwrap_err().to_string().contains("unknown animation"));
        assert!(parse("tileset g terrain=water: grass", &s).unwrap_err().to_string().contains("base / painted"));
        assert!(parse("image b size=10: tiny", &s).is_err());
    }

    #[test]
    fn style_words_are_added_when_sent() {
        let st = Style { description: "cozy storybook".into(), ..Style::default() };
        let e = parse("image barrel: oak barrel\ntileset g terrain=water: grass / water", &st).unwrap();
        assert!(matches!(st.apply(&e[0].request), Request::Image { prompt, .. } if prompt == "oak barrel, cozy storybook"));
        assert!(matches!(st.apply(&e[1].request), Request::Tileset { base, painted, .. } if base == "grass, cozy storybook" && painted == "water, cozy storybook"));
        // Applying twice doesn't repeat the words.
        assert_eq!(st.apply(&st.apply(&e[0].request)), st.apply(&e[0].request));
    }
}
