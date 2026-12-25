//! `pixelforge-cli assets`: list, inspect, tag, check, rename and delete workspace assets.

use std::path::Path;

use clap::Subcommand;
use pixelforge_core::assets::{self, Asset, AssetKind, Index};

#[derive(Subcommand)]
pub enum AssetsCmd {
    /// List assets, optionally filtered.
    List {
        /// Words to match in name, kind, tags, status, source or terms.
        #[arg(default_value = "")]
        search: String,
        #[arg(long)]
        tag: Option<String>,
        /// placeholder, draft, final, or "none" for assets without one.
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        source: Option<String>,
        /// Only assets no map uses (the game itself may still use them, like the hero).
        #[arg(long)]
        unused: bool,
    },
    /// Everything about one asset: size, animations, metadata, and which maps use it.
    Show {
        name: String,
        /// The name is a map (when a sprite has the same name).
        #[arg(long)]
        map: bool,
    },
    /// Set metadata. Tags are added with --tag and removed with --untag; "" clears a field.
    Set {
        /// One or more asset names.
        #[arg(required = true)]
        names: Vec<String>,
        #[arg(long)]
        map: bool,
        #[arg(long = "tag")]
        tags: Vec<String>,
        #[arg(long = "untag")]
        untags: Vec<String>,
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        source: Option<String>,
        #[arg(long)]
        terms: Option<String>,
    },
    /// Report broken references (missing sprites, maps, tilesets). Fails if there are any.
    Check,
    /// A review sheet: every matching asset in one labelled PNG (characters' animations, sprites'
    /// frames, tilesets' terrains painted as a small patch).
    Sheet {
        /// Words to match, like `list`.
        #[arg(default_value = "")]
        search: String,
        #[arg(long)]
        tag: Option<String>,
        #[arg(long, short)]
        output: std::path::PathBuf,
        #[arg(long, default_value_t = 3)]
        scale: usize,
    },
    /// Rename an asset and update every map that refers to it.
    Rename {
        old: String,
        new: String,
        #[arg(long)]
        map: bool,
    },
    /// Move an asset to the workspace's .trash folder. Refuses if a map uses it, unless --force.
    Delete {
        name: String,
        #[arg(long)]
        map: bool,
        #[arg(long)]
        force: bool,
    },
}

fn line(a: &Asset, idx: &Index) -> String {
    let size = match a.kind {
        AssetKind::Map => format!("{}x{} cells", a.size.0, a.size.1),
        AssetKind::Tileset => format!("{} tiles", a.tiles),
        AssetKind::Sprite => format!("{}x{}{}", a.size.0, a.size.1, if a.frames > 1 { format!(", {} frames", a.frames) } else { String::new() }),
    };
    let (source, guessed) = a.source();
    let mut info = vec![size];
    if !a.meta.status.is_empty() {
        info.push(a.meta.status.clone());
    }
    if !source.is_empty() {
        info.push(if guessed { format!("{source}?") } else { source });
    }
    if !a.meta.tags.is_empty() {
        info.push(format!("#{}", a.meta.tags.join(" #")));
    }
    let n = idx.uses_of(a).len();
    if a.kind != AssetKind::Map || n > 0 {
        info.push(if n == 0 { "unused".into() } else { format!("used {n}x") });
    }
    format!("{:8} {:24} {}", a.kind.label(), a.name, info.join("  ·  "))
}

fn pick<'a>(idx: &'a Index, name: &str, map: bool) -> Result<&'a Asset, String> {
    let found = if map {
        idx.get(AssetKind::Map, name)
    } else {
        idx.get(AssetKind::Sprite, name).or_else(|| idx.get(AssetKind::Tileset, name)).or_else(|| idx.get(AssetKind::Map, name))
    };
    found.ok_or_else(|| format!("no asset named {name}"))
}

pub fn run(dir: &Path, cmd: AssetsCmd) -> Result<(), Box<dyn std::error::Error>> {
    let idx = assets::index(dir);
    match cmd {
        AssetsCmd::List { search, tag, status, source, unused } => {
            let mut n = 0;
            for a in &idx.assets {
                let keep = a.matches(&search)
                    && tag.as_ref().is_none_or(|t| a.meta.tags.iter().any(|x| x.eq_ignore_ascii_case(t)))
                    && status.as_ref().is_none_or(|s| if s == "none" { a.meta.status.is_empty() } else { a.meta.status.eq_ignore_ascii_case(s) })
                    && source.as_ref().is_none_or(|s| a.source().0.eq_ignore_ascii_case(s))
                    && (!unused || idx.uses_of(a).is_empty());
                if keep {
                    println!("{}", line(a, &idx));
                    n += 1;
                }
            }
            println!("{n} of {} assets", idx.assets.len());
            if !idx.problems.is_empty() {
                println!("{} broken reference(s): run `assets check`", idx.problems.len());
            }
        }
        AssetsCmd::Show { name, map } => {
            let a = pick(&idx, &name, map)?;
            println!("{}", line(a, &idx));
            println!("file      {}", a.path.display());
            match a.kind {
                AssetKind::Map => println!("tileset   {}\nlevels    {}", a.tileset, a.frames),
                _ => {
                    println!("size      {}x{} px, {} frame(s), {} colours", a.size.0, a.size.1, a.frames, a.colors);
                    if !a.animations.is_empty() {
                        println!("anims     {}", a.animations.join(", "));
                    }
                }
            }
            let (source, guessed) = a.source();
            println!("status    {}", if a.meta.status.is_empty() { "-" } else { &a.meta.status });
            println!("source    {}{}", if source.is_empty() { "-" } else { &source }, if guessed && !source.is_empty() { " (guessed; set it with `assets set`)" } else { "" });
            println!("terms     {}", if a.meta.terms.is_empty() { "-" } else { &a.meta.terms });
            println!("tags      {}", if a.meta.tags.is_empty() { "-".into() } else { a.meta.tags.join(", ") });
            if let Some(p) = &a.pixelized_from {
                println!("pixelized {p}");
            }
            if a.reference {
                println!("reference yes (not exported to the game)");
            }
            if !a.notes.is_empty() {
                println!("notes     {}", a.notes);
            }
            let uses = idx.uses_of(a);
            if uses.is_empty() {
                println!("used by   no map");
            }
            for (i, u) in uses.iter().enumerate() {
                println!("{} {}: {}", if i == 0 { "used by  " } else { "         " }, u.map, u.what);
            }
        }
        AssetsCmd::Set { names, map, tags, untags, status, source, terms } => {
            for name in names {
                let kind = pick(&idx, &name, map)?.kind;
                let meta = assets::update_meta(dir, kind, &name, |m| {
                    for t in &tags {
                        m.add_tag(t);
                    }
                    for t in &untags {
                        m.remove_tag(t);
                    }
                    if let Some(s) = &status {
                        m.status = s.trim().to_string();
                    }
                    if let Some(s) = &source {
                        m.source = s.trim().to_string();
                    }
                    if let Some(s) = &terms {
                        m.terms = s.trim().to_string();
                    }
                })?;
                println!("{name}: {}", serde_json::to_string(&meta)?);
            }
        }
        AssetsCmd::Check => {
            for p in &idx.problems {
                println!("{}: {}", p.map, p.message);
            }
            if !idx.problems.is_empty() {
                return Err(format!("{} broken reference(s)", idx.problems.len()).into());
            }
            println!("No broken references in {} assets", idx.assets.len());
        }
        AssetsCmd::Sheet { search, tag, output, scale } => {
            let pick: Vec<_> = idx
                .assets
                .iter()
                .filter(|a| a.kind != assets::AssetKind::Map && a.matches(&search) && tag.as_ref().is_none_or(|t| a.meta.tags.iter().any(|x| x.eq_ignore_ascii_case(t))))
                .collect();
            if pick.is_empty() {
                return Err("no assets match".into());
            }
            crate::sheet::render(dir, &pick, scale.max(1), &output)?;
            println!("Wrote {} ({} assets)", output.display(), pick.len());
        }
        AssetsCmd::Rename { old, new, map } => {
            let kind = pick(&idx, &old, map)?.kind;
            let r = assets::rename(dir, kind, &old, &new)?;
            println!("Renamed {} {old} to {new}", kind.label());
            for (m, n) in &r.maps {
                println!("  updated {n} reference(s) in map {m}");
            }
        }
        AssetsCmd::Delete { name, map, force } => {
            let kind = pick(&idx, &name, map)?.kind;
            let to = assets::delete(dir, kind, &name, force)?;
            println!("Moved {name} to {}", to.display());
        }
    }
    Ok(())
}
