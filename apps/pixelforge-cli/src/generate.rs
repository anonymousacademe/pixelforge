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

#[derive(Subcommand)]
pub enum GenerateCmd {
    /// Generations left on the account.
    Balance,
    /// What generating has cost in this workspace.
    Log,
    /// Set the confirm limit: runs estimated above it need --yes (the app asks).
    Limit { generations: f64 },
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
        GenerateCmd::Image { prompt, size: sz, opaque, look, common } => {
            let (width, height) = size(&sz)?;
            (Request::Image { prompt, width, height, view: look.view, outline: look.outline, detail: look.detail, transparent: !opaque, seed: common.seed }, common)
        }
        GenerateCmd::Character { prompt, size, directions, animations, frames, no_mirror, look, common } => (
            Request::Character { prompt, size, view: look.view, outline: look.outline, detail: look.detail, directions, animations, frames, mirror_east: !no_mirror, seed: common.seed },
            common,
        ),
        GenerateCmd::Tileset { base, painted, terrain, tile, painted_walkable, base_solid, common } => (
            Request::Tileset { base, painted, terrain_name: terrain, tile, base_walkable: !base_solid, painted_walkable, seed: common.seed },
            common,
        ),
        GenerateCmd::Animate { sprite, motion, tag, frames, frame, common } => (Request::Animate { sprite, frame, motion, tag, frames, seed: common.seed }, common),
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
    let mut last = String::new();
    let r = pixelforge_gen::run(&provider, dir, &name, &req, &mut |m: &str| {
        // Job progress repeats with a growing timer; print each step once.
        let step = m.split(" (").next().unwrap_or(m).to_string();
        if step != last {
            eprintln!("{m}");
            last = step;
        }
    })?;
    println!(
        "Saved {} ({} generations used, {} left)",
        r.path.display(),
        r.used.map_or("?".into(), |u| u.to_string()),
        r.left.map_or("?".into(), |l| format!("{:.0}", l.floor()))
    );
    Ok(())
}
