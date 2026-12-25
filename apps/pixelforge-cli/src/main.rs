//! pixelforge from the command line. Grows into the batch exporter and the MCP server.

mod assets;
mod generate;
mod pixelize;
mod sheet;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use pixelforge_core::workspace::{self, DocKind};
use pixelforge_render::{Image, RenderOptions, composite, render_map};

#[derive(Parser)]
#[command(name = "pixelforge-cli", about = "List, render, export, pixelize, generate and manage pixelforge assets")]
struct Cli {
    /// Workspace folder (default: $PIXELFORGE_DIR or ./art)
    #[arg(long, global = true)]
    dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List the sprites and maps in the workspace.
    List,
    /// Render one sprite frame to a PNG.
    Sprite {
        name: String,
        #[arg(short, long)]
        out: PathBuf,
        #[arg(long, default_value_t = 0)]
        frame: usize,
        #[arg(long, default_value_t = 1)]
        scale: usize,
    },
    /// Export the workspace for a game (game.json, maps, tilesets, sprite sheets).
    Export {
        /// Output folder (created if missing).
        #[arg(short, long)]
        out: PathBuf,
    },
    /// Render a map to a PNG.
    Map {
        name: String,
        #[arg(short, long)]
        out: PathBuf,
        /// Isometric: hide the levels above this one.
        #[arg(long)]
        top_level: Option<usize>,
        #[arg(long)]
        hide_roofs: bool,
        #[arg(long, default_value_t = 1)]
        scale: usize,
    },
    /// Generate art with PixelLab: image, character, tileset, animate; balance and log.
    #[command(subcommand)]
    Generate(generate::GenerateCmd),
    /// Manage assets: list, show, tag, check references, rename, delete.
    #[command(subcommand)]
    Assets(assets::AssetsCmd),
    /// Convert images (AI art, sketches, textures, upscaled pixel art) into pixel-art sprites.
    Pixelize(Box<pixelize::PixelizeArgs>),
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let dir = cli.dir.or_else(|| std::env::var_os("PIXELFORGE_DIR").map(PathBuf::from)).unwrap_or_else(|| "art".into());
    match run(&dir, cli.command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(dir: &std::path::Path, command: Command) -> Result<(), Box<dyn std::error::Error>> {
    match command {
        Command::List => {
            for d in workspace::scan(dir) {
                let kind = if d.kind == DocKind::Sprite { "sprite" } else { "map" };
                println!("{kind:6}  {}{}", d.name, if d.detail.is_empty() { String::new() } else { format!("  ({})", d.detail) });
            }
        }
        Command::Sprite { name, out, frame, scale } => {
            let s = workspace::load_sprite(dir, &name)?;
            if frame >= s.frame_count() {
                return Err(format!("{name} has {} frames", s.frame_count()).into());
            }
            upscale(&composite(&s, frame, None), scale).save_png(&out)?;
        }
        Command::Export { out } => {
            let r = pixelforge_render::export::export_workspace(dir, &out)?;
            println!("Exported {} maps, {} tilesets, {} sprites to {}", r.maps, r.tilesets, r.sprites, out.display());
            for w in &r.warnings {
                println!("warning: {w}");
            }
        }
        Command::Map { name, out, top_level, hide_roofs, scale } => {
            let m = workspace::load_map(dir, &name)?;
            let ts = workspace::load_sprite(dir, &m.tileset)?;
            upscale(&render_map(&m, &ts, &RenderOptions { top_level, hide_roofs, ..Default::default() }), scale).save_png(&out)?;
        }
        Command::Pixelize(args) => pixelize::run(dir, *args)?,
        Command::Assets(cmd) => assets::run(dir, cmd)?,
        Command::Generate(cmd) => generate::run(dir, cmd)?,
    }
    Ok(())
}

fn upscale(img: &Image, scale: usize) -> Image {
    if scale <= 1 {
        return img.clone();
    }
    let mut out = Image::new(img.width * scale, img.height * scale);
    for y in 0..out.height {
        for x in 0..out.width {
            out.put(x, y, img.pixel(x / scale, y / scale));
        }
    }
    out
}
