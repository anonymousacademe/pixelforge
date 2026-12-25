//! `pixelforge-cli generate`: make art with PixelLab into the workspace.

use std::path::Path;

use clap::{Args, Subcommand};
use pixelforge_core::generate::{self, DETAILS, OUTLINES, Request, Settings, VIEWS};
use pixelforge_gen::{PixelLab, Provider};

#[derive(Args)]
pub struct Common {
    /// Sprite name to save as (default: suggested from the prompt).
    #[arg(long)]
    name: Option<String>,
    /// Run even if it costs more than the confirm limit (.pixelforge/generate.json, default 10).
    #[arg(long)]
    yes: bool,
    /// Only print what it would cost.
    #[arg(long)]
    estimate: bool,
    #[arg(long)]
    seed: Option<u64>,
}

#[derive(Args)]
pub struct Look {
    /// low top-down, high top-down or side.
    #[arg(long, default_value = VIEWS[0])]
    view: String,
    #[arg(long, default_value = OUTLINES[0])]
    outline: String,
    #[arg(long, default_value = DETAILS[1])]
    detail: String,
}

/// PixelLab's better models, and copying the look of other assets.
#[derive(Args)]
pub struct Better {
    /// A set of candidates from PixelLab's better model (10–25 generations; tilesets 15).
    #[arg(long, conflicts_with = "flash")]
    pro: bool,
    /// One image from the better model (5–9 generations).
    #[arg(long)]
    flash: bool,
    /// Copy the look of these workspace assets (comma-separated; needs --pro or --flash).
    #[arg(long, value_delimiter = ',')]
    style: Vec<String>,
}

impl Better {
    fn quality(&self) -> generate::Quality {
        if self.pro {
            generate::Quality::Pro
        } else if self.flash {
            generate::Quality::Flash
        } else {
            generate::Quality::Standard
        }
    }
}

#[derive(Subcommand)]
pub enum GenerateCmd {
    /// Generations left on the account.
    Balance,
    /// What generating has cost in this workspace.
    Log,
    /// Set the confirm limit: runs estimated above it need --yes (the app asks).
    Limit { generations: f64 },
    /// Run the automatic checks again on generated sprites (all, or the ones named) and tag the
    /// flagged ones `needs-fix` (the tag is removed from ones that now pass). Free.
    Check { names: Vec<String> },
    /// Draw the candidates of an asset made with --pro (or `pro` in a kit), numbered, the one in
    /// use outlined.
    Candidates {
        name: String,
        #[arg(short, long)]
        out: std::path::PathBuf,
        #[arg(long, default_value_t = 4)]
        scale: usize,
    },
    /// Use another of an asset's candidates (by its number in `generate candidates`). Free.
    Pick { name: String, index: usize },
    /// Show the workspace style (.pixelforge/style.json): words added to every description,
    /// the palette results are locked to, and the default view, outline, detail and sizes.
    Style,
    /// Generate every asset in a list (see the format in `pixelforge_core::generate::kit`), in
    /// order, under the workspace style. Assets already made are skipped, so a stopped run picks
    /// up where it left off. Results are tagged with the list's name.
    Kit {
        file: std::path::PathBuf,
        /// Only print the plan and what it would cost.
        #[arg(long)]
        estimate: bool,
        /// Run even if the whole list costs more than the confirm limit.
        #[arg(long)]
        yes: bool,
        /// Tag for the results (default: the list's file name).
        #[arg(long)]
        tag: Option<String>,
        /// Make these again (comma-separated names): the old ones go to the workspace's .trash.
        #[arg(long, value_delimiter = ',')]
        redo: Vec<String>,
    },
    /// One still image: a prop, item or creature.
    Image {
        prompt: String,
        /// WxH, each side 16+ and divisible by 4.
        #[arg(long, default_value = "32x32")]
        size: String,
        /// Keep the background instead of making it transparent.
        #[arg(long)]
        opaque: bool,
        #[command(flatten)]
        better: Better,
        #[command(flatten)]
        look: Look,
        #[command(flatten)]
        common: Common,
    },
    /// A character facing 4 or 8 ways, with template animations.
    Character {
        prompt: String,
        /// Frame size, 32–256.
        #[arg(long, default_value_t = 32)]
        size: u32,
        #[arg(long, default_value_t = 4)]
        directions: u8,
        /// Template animation (repeat): walking, "idle breathing", running, punch, ...
        #[arg(long = "anim")]
        animations: Vec<String>,
        /// Frames per animation: 4, 8, 12 or 16.
        #[arg(long, default_value_t = 8)]
        frames: u32,
        /// Pay for the east-facing clips instead of mirroring the west ones.
        #[arg(long)]
        no_mirror: bool,
        #[command(flatten)]
        look: Look,
        #[command(flatten)]
        common: Common,
    },
    /// A map tileset: a base fill plus one auto-tiling terrain painted over it.
    Tileset {
        /// The terrain that fills the map, e.g. "short green grass".
        #[arg(long)]
        base: String,
        /// The terrain painted over it, e.g. "clear pond water".
        #[arg(long)]
        painted: String,
        /// The painted terrain's name in the editor, e.g. water.
        #[arg(long)]
        terrain: String,
        /// 16, 24 or 32.
        #[arg(long, default_value_t = 16)]
        tile: u32,
        /// The painted terrain can be walked on (default: it blocks, like water).
        #[arg(long)]
        painted_walkable: bool,
        /// The base blocks movement.
        #[arg(long)]
        base_solid: bool,
        #[command(flatten)]
        better: Better,
        #[command(flatten)]
        common: Common,
    },
    /// Animate a frame of a workspace sprite from a description of the motion.
    Animate {
        sprite: String,
        motion: String,
        /// Tag name for the frames, e.g. idle.
        #[arg(long, default_value = "idle")]
        tag: String,
        /// A multiple of 4 from 4 to 40.
        #[arg(long, default_value_t = 8)]
        frames: u32,
        #[arg(long, default_value_t = 0)]
        frame: usize,
        #[command(flatten)]
        common: Common,
    },
}

fn size(s: &str) -> Result<(u32, u32), String> {
    let (w, h) = s.split_once(['x', 'X']).ok_or("size is WxH, e.g. 32x32")?;
    Ok((w.trim().parse().map_err(|_| "bad width")?, h.trim().parse().map_err(|_| "bad height")?))
}

pub fn run(dir: &Path, cmd: GenerateCmd) -> Result<(), Box<dyn std::error::Error>> {
    let (req, common) = match cmd {
        GenerateCmd::Balance => {
            let b = PixelLab::connect()?.balance()?;
            println!("{}: {:.0} of {:.0} generations left{}", if b.plan.is_empty() { "PixelLab" } else { &b.plan }, b.generations.floor(), b.total, if b.usd > 0.0 { format!(", ${:.2} credit", b.usd) } else { String::new() });
            return Ok(());
        }
        GenerateCmd::Log => {
            let log = generate::ledger(dir);
            for e in &log {
                let used = e.used.map_or("?".into(), |u| format!("{u}"));
                println!("{}  {:9} {:24} used {used} (est. {}){}", e.time, e.mode, e.name, e.estimate, e.error.as_ref().map_or(String::new(), |x| format!("  FAILED: {x}")));
            }
            println!("{} runs, {} generations used", log.len(), generate::spent_since(dir, 0));
            return Ok(());
        }
        GenerateCmd::Limit { generations } => {
            let s = Settings { confirm_over: generations, ..Settings::load(dir) };
            s.save(dir)?;
            println!("Runs estimated above {generations} generations now need --yes (the app asks)");
            return Ok(());
        }
        GenerateCmd::Style => {
            match generate::style::Style::load(dir)? {
                None => println!("No style yet: write {} (see the README)", generate::style::Style::path(dir).display()),
                Some(st) => println!("{}", serde_json::to_string_pretty(&st)?),
            }
            return Ok(());
        }
        GenerateCmd::Check { names } => {
            let (mut n, mut bad) = (0, 0);
            for d in pixelforge_core::workspace::scan(dir) {
                if d.kind != pixelforge_core::workspace::DocKind::Sprite || !(names.is_empty() || names.contains(&d.name)) {
                    continue;
                }
                let Ok(mut sp) = pixelforge_core::Sprite::load(&d.path) else { continue };
                let Some(mut p) = generate::Provenance::of(&sp) else { continue };
                n += 1;
                p.checks = generate::check::check(&sp, &p.request);
                sp.extra.insert(generate::KEY.into(), serde_json::to_value(&p)?);
                let mut meta = pixelforge_core::assets::Meta::of(&sp.extra);
                meta.tags.retain(|t| t != generate::check::FLAG);
                if !p.checks.is_empty() {
                    meta.add_tag(generate::check::FLAG);
                    bad += 1;
                    println!("{}: {}", d.name, p.checks.join("; "));
                }
                meta.store(&mut sp.extra);
                sp.save(&d.path)?;
            }
            println!("Checked {n} generated sprites: {bad} flagged");
            return Ok(());
        }
        GenerateCmd::Kit { file, estimate, yes, tag, redo } => return kit(dir, &file, estimate, yes, tag, &redo),
        GenerateCmd::Candidates { name, out, scale } => {
            let list = pixelforge_gen::candidates(dir, &name);
            if list.is_empty() {
                return Err(format!("{name} has no candidates (only pro images are made as a set)").into());
            }
            let pics = list.iter().map(|p| pixelforge_render::decode::decode(&std::fs::read(p)?).map(|d| d.image).map_err(Into::into)).collect::<Result<Vec<_>, Box<dyn std::error::Error>>>()?;
            let picked = pixelforge_core::workspace::load_sprite(dir, &name).ok().and_then(|s| generate::Provenance::of(&s)).and_then(|p| p.ids["picked"].as_u64()).map(|i| i as usize);
            crate::sheet::candidates(&pics, picked, scale, &out)?;
            println!("Wrote {} ({} candidates{}); use another with `generate pick {name} N`", out.display(), pics.len(), picked.map_or(String::new(), |i| format!(", {i} in use")));
            return Ok(());
        }
        GenerateCmd::Pick { name, index } => {
            let r = pixelforge_gen::pick(dir, &name, index)?;
            println!("{name} now uses candidate {index}");
            for c in &r.checks {
                println!("Check: {c}");
            }
            return Ok(());
        }
        GenerateCmd::Image { prompt, size: sz, opaque, better, look, common } => {
            let (width, height) = size(&sz)?;
            (Request::Image { prompt, width, height, view: look.view, outline: look.outline, detail: look.detail, transparent: !opaque, role: None, quality: better.quality(), style_from: better.style, seed: common.seed }, common)
        }
        GenerateCmd::Character { prompt, size, directions, animations, frames, no_mirror, look, common } => (
            Request::Character { prompt, size, view: look.view, outline: look.outline, detail: look.detail, directions, animations, frames, mirror_east: !no_mirror, seed: common.seed },
            common,
        ),
        GenerateCmd::Tileset { base, painted, terrain, tile, painted_walkable, base_solid, better, common } => (
            Request::Tileset { base, painted, terrain_name: terrain, tile, base_walkable: !base_solid, painted_walkable, into: None, side: false, quality: better.quality(), style_from: better.style, seed: common.seed },
            common,
        ),
        GenerateCmd::Animate { sprite, motion, tag, frames, frame, common } => (Request::Animate { sprite, frame, pose: None, motion, tag, frames, seed: common.seed }, common),
    };
    req.validate()?;
    let name = common.name.unwrap_or_else(|| pixelforge_gen::suggest_name(dir, &req));
    let est = req.estimate();
    println!("{} \"{}\" as {name}: about {est} generation{}", req.mode(), req.summary(), if est == 1.0 { "" } else { "s" });
    if common.estimate {
        return Ok(());
    }
    let settings = Settings::load(dir);
    if settings.needs_confirm(est) && !common.yes {
        return Err(format!("that's more than {} generations: add --yes to go ahead", settings.confirm_over).into());
    }
    let provider = PixelLab::connect()?;
    let r = pixelforge_gen::run(&provider, dir, &name, &req, &mut printer())?;
    println!(
        "Saved {} ({} generations used, {} left)",
        r.path.display(),
        r.used.map_or("?".into(), |u| u.to_string()),
        r.left.map_or("?".into(), |l| format!("{:.0}", l.floor()))
    );
    for c in &r.checks {
        println!("Check: {c}");
    }
    let n = pixelforge_gen::candidates(dir, &name).len();
    if n > 0 {
        println!("{n} candidates: see them with `generate candidates {name} -o sheet.png`, use another with `generate pick {name} N`");
    }
    Ok(())
}

/// Prints progress, each step once (job progress repeats with a growing timer).
fn printer() -> impl FnMut(&str) {
    let mut last = String::new();
    move |m: &str| {
        let step = m.split(" (").next().unwrap_or(m).to_string();
        if step != last {
            eprintln!("  {m}");
            last = step;
        }
    }
}

/// Has this list entry been made already?
fn done(dir: &Path, e: &generate::kit::Entry) -> bool {
    match &e.request {
        Request::Tileset { into: Some(t), terrain_name, .. } => pixelforge_core::workspace::load_sprite(dir, t).is_ok_and(|s| s.terrains.iter().any(|x| &x.name == terrain_name)),
        _ => pixelforge_core::workspace::sprite_path(dir, &e.name).exists(),
    }
}

fn kit(dir: &Path, file: &Path, estimate_only: bool, yes: bool, tag: Option<String>, redo: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let style = generate::style::Style::load(dir)?;
    if style.is_none() {
        eprintln!("No style in this workspace ({}); using defaults", generate::style::Style::path(dir).display());
    }
    let st = style.unwrap_or_default();
    let text = std::fs::read_to_string(file)?;
    let entries = generate::kit::parse(&text, &st)?;
    let tag = tag.unwrap_or_else(|| file.file_stem().map(|s| s.to_string_lossy().replace([' ', '.'], "_")).unwrap_or_default());
    for name in redo {
        let Some(e) = entries.iter().find(|e| &e.name == name) else { return Err(format!("{name} isn't in {}", file.display()).into()) };
        if matches!(e.request, Request::Tileset { .. }) {
            return Err(format!("{name} is a tileset: delete it with `assets delete` to make it again").into());
        }
    }
    let redoing = |e: &&generate::kit::Entry| redo.contains(&e.name);
    let todo: Vec<_> = entries.iter().filter(|e| redoing(e) || !done(dir, e)).collect();
    let total: f64 = todo.iter().map(|e| e.request.estimate()).sum::<f64>() + 0.0;
    for e in &entries {
        let mark = if todo.contains(&e) { format!("~{:>2}", e.request.estimate()) } else { "done".into() };
        println!("{mark}  {:9} {:20} {}", e.request.mode(), e.name, e.request.summary());
    }
    println!("{} of {} to make, about {total} generations{}", todo.len(), entries.len(), if st.name.is_empty() { String::new() } else { format!(", style \"{}\"", st.name) });
    if estimate_only || todo.is_empty() {
        return Ok(());
    }
    let settings = Settings::load(dir);
    if settings.needs_confirm(total) && !yes {
        return Err(format!("that's more than {} generations: add --yes to go ahead", settings.confirm_over).into());
    }
    let provider = PixelLab::connect()?;
    for name in redo {
        if pixelforge_core::workspace::sprite_path(dir, name).exists() {
            let to = pixelforge_core::assets::delete(dir, pixelforge_core::assets::AssetKind::Sprite, name, true)?;
            println!("Moved the old {name} to {}", to.display());
        }
    }
    let (mut spent, mut made, mut flagged) = (0.0, 0, Vec::new());
    for e in todo {
        println!("{} {} ({}):", e.request.mode(), e.name, e.request.summary());
        match pixelforge_gen::run(&provider, dir, &e.name, &e.request, &mut printer()) {
            Ok(r) => {
                spent += r.used.unwrap_or(0.0);
                made += 1;
                let kind = if matches!(e.request, Request::Tileset { .. }) { pixelforge_core::assets::AssetKind::Tileset } else { pixelforge_core::assets::AssetKind::Sprite };
                let _ = pixelforge_core::assets::update_meta(dir, kind, &e.name, |m| {
                    m.add_tag(&tag);
                    if m.status.is_empty() {
                        m.status = "draft".into();
                    }
                });
                println!("  saved ({} used, {} left)", r.used.map_or("?".into(), |u| u.to_string()), r.left.map_or("?".into(), |l| format!("{:.0}", l.floor())));
                for c in &r.checks {
                    println!("  check: {c}");
                }
                let n = pixelforge_gen::candidates(dir, &e.name).len();
                if n > 0 {
                    println!("  {n} candidates (`generate candidates {}` to see them)", e.name);
                }
                if !r.checks.is_empty() {
                    flagged.push(e.name.clone());
                }
            }
            Err(err) => {
                println!("Stopped at line {} ({err}). {made} made, {spent} generations used; run again to continue.", e.line);
                return Err(err.into());
            }
        }
    }
    println!("Done: {made} made, {spent} generations used");
    if !flagged.is_empty() {
        println!("Flagged {} (tagged {}): {}. Look at them, then --redo the bad ones.", flagged.len(), generate::check::FLAG, flagged.join(", "));
    }
    Ok(())
}
