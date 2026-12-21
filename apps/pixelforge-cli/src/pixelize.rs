//! `pixelforge-cli pixelize`: images → pixel-art sprites, one file or a batch.

use std::path::{Path, PathBuf};

use clap::Args;
use pixelforge_core::color::parse_hex;
use pixelforge_core::pixelize::presets::{self, named_palette, parse_colors, parse_ramp};
use pixelforge_core::pixelize::{
    Background, Dither, GridMode, Layout, Outline, PaletteMode, PixelizeOptions, Rect, RgbaImage, SourceKind, Target, auto_slice, grid_rects, pixelize, pixelize_sheet,
};
use pixelforge_core::workspace;
use pixelforge_render::decode::decode_file;
use pixelforge_render::{Image, composite};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Args)]
pub struct PixelizeArgs {
    /// Source images (PNG, JPEG or WebP).
    #[arg(required = true)]
    inputs: Vec<PathBuf>,
    /// Output sprite JSON; with several inputs, a folder (one <stem>.json each). Default: the
    /// workspace folder.
    #[arg(short, long)]
    out: Option<PathBuf>,
    /// Size preset: tile16, tile32, char16, char16x24, char32, item16, portrait48, portrait64.
    #[arg(long)]
    preset: Option<String>,
    /// illustration, pixel-styled, sketch, texture or true-pixels.
    #[arg(long)]
    source: Option<String>,
    /// Fit inside WxH (default 32x32).
    #[arg(long, value_name = "WxH")]
    size: Option<String>,
    /// Exactly WxH, edge to edge (tiles).
    #[arg(long, value_name = "WxH", conflicts_with = "size")]
    exact: Option<String>,
    /// One pixel per detected grid cell.
    #[arg(long, conflicts_with_all = ["size", "exact"])]
    native: bool,
    /// Output pixels per source pixel.
    #[arg(long, conflicts_with_all = ["size", "exact", "native"])]
    scale: Option<f32>,
    /// auto, off, a minimum confidence (e.g. 0.4), or a manual grid: PERIOD[,PHASEX,PHASEY].
    #[arg(long, default_value = "auto")]
    grid: String,
    /// own (default), own:N, project, sprite:NAME (lock to a sprite or tileset's palette), a
    /// preset (endesga-32, pico-8, sweetie-16, gameboy, 1bit) or hex colours "#a,#b,...".
    #[arg(long)]
    palette: Option<String>,
    /// Map onto material ramps: name=#a,#b,#c[:w1,w2,w3], repeatable; or "project" for the
    /// project's ramps.
    #[arg(long)]
    ramp: Vec<String>,
    /// auto, alpha, keep, or key:#RRGGBB[:TOL] (chroma key, TOL in OKLab, default 0.1).
    #[arg(long, default_value = "auto")]
    background: String,
    /// Transparent margin around sprites.
    #[arg(long)]
    margin: Option<usize>,
    /// none, darkest, selective or a hex colour.
    #[arg(long)]
    outline: Option<String>,
    /// Keep orphan pixels.
    #[arg(long)]
    keep_orphans: bool,
    /// Remove islands smaller than this many pixels.
    #[arg(long, default_value_t = 0)]
    min_island: usize,
    /// Don't erode the subject mask by one source pixel.
    #[arg(long)]
    no_halo_erode: bool,
    /// none, ordered or fs (Floyd-Steinberg).
    #[arg(long, default_value = "none")]
    dither: String,
    /// OKLab contrast lift cap for locked palettes (0 = off).
    #[arg(long)]
    lift: Option<f32>,
    /// Use only this part of the source: X,Y,W,H (e.g. to drop a watermark strip).
    #[arg(long, value_name = "X,Y,W,H")]
    crop: Option<String>,
    /// Slice a sheet: grid:COLSxROWS[+OX,OY][/GX,GY], or auto[:GAP] (transparent gutters).
    #[arg(long)]
    slice: Option<String>,
    /// With --slice: lay the slices out as tiles this many columns wide (default: frames).
    #[arg(long)]
    tiles: Option<usize>,
    /// Sprite name (default: the output file stem).
    #[arg(long)]
    name: Option<String>,
    /// Also write a PNG preview of the result (first frame or the tile sheet).
    #[arg(long)]
    preview: Option<PathBuf>,
    #[arg(long, default_value_t = 4)]
    preview_scale: usize,
    /// Overwrite existing sprites.
    #[arg(long)]
    force: bool,
}

fn wxh(s: &str) -> Res<(usize, usize)> {
    let (w, h) = s.split_once(['x', 'X']).ok_or_else(|| format!("size {s:?}: use WxH"))?;
    Ok((w.trim().parse()?, h.trim().parse()?))
}

fn nums<T: std::str::FromStr>(s: &str) -> Res<Vec<T>>
where
    T::Err: std::error::Error + 'static,
{
    Ok(s.split(',').map(|t| t.trim().parse::<T>()).collect::<Result<_, _>>()?)
}

/// Options from the flags, on top of the preset.
fn options(a: &PixelizeArgs, dir: &Path, lossy: bool) -> Res<PixelizeOptions> {
    let mut o = PixelizeOptions { jpeg: lossy, ..Default::default() };
    if let Some(p) = &a.preset {
        presets::apply_preset(p, &mut o)?;
    }
    if let Some(s) = &a.source {
        o.source = match s.as_str() {
            "illustration" => SourceKind::Illustration,
            "pixel-styled" | "pixel" => SourceKind::PixelStyled,
            "sketch" => SourceKind::Sketch,
            "texture" => SourceKind::Texture,
            "true-pixels" | "true" => SourceKind::TruePixels,
            _ => return Err(format!("unknown source {s:?}").into()),
        };
    }
    if let Some(s) = &a.size {
        let (w, h) = wxh(s)?;
        o.target = Target::Fit { w, h };
    }
    if let Some(s) = &a.exact {
        let (w, h) = wxh(s)?;
        o.target = Target::Exact { w, h };
    }
    if a.native {
        o.target = Target::Native;
    }
    if let Some(f) = a.scale {
        o.target = Target::Scale(f);
    }
    o.grid = match a.grid.as_str() {
        "auto" => GridMode::Auto { min_conf: None },
        "off" => GridMode::Off,
        g if !g.contains(',') && g.parse::<f32>().is_ok_and(|v| v < 1.0) => GridMode::Auto { min_conf: Some(g.parse()?) },
        g => {
            let v: Vec<f32> = nums(g)?;
            GridMode::Manual { period: v[0], phase: (v.get(1).copied().unwrap_or(0.0), v.get(2).copied().unwrap_or(0.0)) }
        }
    };
    o.palette = match a.palette.as_deref() {
        None | Some("own") => PaletteMode::Own { max: 16 },
        Some(p) if p.starts_with("own:") => PaletteMode::Own { max: p[4..].parse()? },
        Some("project") => PaletteMode::Lock(presets::project_palette(dir)?.ok_or("no project palette set (.pixelforge/project.json)")?),
        Some(p) if p.starts_with("sprite:") => PaletteMode::Lock(workspace::load_sprite(dir, &p[7..])?.palette),
        Some(p) => match named_palette(p) {
            Some(c) => PaletteMode::Lock(c),
            None => PaletteMode::Lock(parse_colors(p)?),
        },
    };
    if !a.ramp.is_empty() {
        let mut ramps = Vec::new();
        for r in &a.ramp {
            if r == "project" {
                ramps.extend(presets::project_ramps(dir)?);
            } else {
                ramps.push(parse_ramp(r)?);
            }
        }
        if ramps.is_empty() {
            return Err("no ramps (the project has none)".into());
        }
        o.palette = PaletteMode::Ramps(ramps);
    }
    o.background = match a.background.as_str() {
        "auto" => Background::Auto,
        "alpha" => Background::Alpha,
        "keep" => Background::Keep,
        k if k.starts_with("key:") => {
            let mut parts = k[4..].split(':');
            let color = parse_hex(parts.next().unwrap_or_default())?;
            let tol = parts.next().map(str::parse).transpose()?.unwrap_or(0.1);
            Background::Key { color, tol }
        }
        b => return Err(format!("unknown background {b:?}").into()),
    };
    if let Some(m) = a.margin {
        o.margin = m;
    }
    if let Some(ol) = &a.outline {
        o.outline = match ol.as_str() {
            "none" => Outline::None,
            "darkest" => Outline::Darkest,
            "selective" => Outline::Selective,
            c => Outline::Color(parse_hex(c)?),
        };
    }
    o.cleanup.orphans = !a.keep_orphans;
    o.cleanup.min_island = a.min_island;
    o.cleanup.halo_erode = !a.no_halo_erode;
    o.dither = match a.dither.as_str() {
        "none" => Dither::None,
        "ordered" => Dither::Ordered2x2,
        "fs" => Dither::FloydSteinberg,
        d => return Err(format!("unknown dither {d:?}").into()),
    };
    if let Some(l) = a.lift {
        o.lift = l;
    }
    Ok(o)
}

fn slices(a: &PixelizeArgs, img: &RgbaImage, o: &PixelizeOptions) -> Res<Option<Vec<Rect>>> {
    let Some(s) = &a.slice else { return Ok(None) };
    if let Some(rest) = s.strip_prefix("grid:") {
        let (spec, gutter) = rest.split_once('/').unwrap_or((rest, "0,0"));
        let (cr, offset) = spec.split_once('+').unwrap_or((spec, "0,0"));
        let (cols, rows) = wxh(cr)?;
        let (off, gut): (Vec<usize>, Vec<usize>) = (nums(offset)?, nums(gutter)?);
        let r = grid_rects(img.width, img.height, cols, rows, (off[0], off[1]), (gut[0], gut[1]));
        return if r.is_empty() { Err("the slice grid doesn't fit the image".into()) } else { Ok(Some(r)) };
    }
    if s == "auto" || s.starts_with("auto:") {
        let gap = s.strip_prefix("auto:").map(str::parse).transpose()?.unwrap_or(4);
        let r = auto_slice(img, o, gap)?;
        if r.is_empty() {
            return Err("no slices found".into());
        }
        return Ok(Some(r));
    }
    Err(format!("unknown slice {s:?}: use grid:COLSxROWS[+OX,OY][/GX,GY] or auto[:GAP]").into())
}

pub fn run(dir: &Path, a: PixelizeArgs) -> Res<()> {
    let many = a.inputs.len() > 1;
    for input in &a.inputs {
        let stem = input.file_stem().and_then(|s| s.to_str()).ok_or("bad input file name")?.to_string();
        let out = match &a.out {
            Some(o) if many || o.is_dir() => o.join(format!("{stem}.json")),
            Some(o) => o.clone(),
            None => workspace::sprite_path(dir, &stem),
        };
        if out.exists() && !a.force {
            return Err(format!("{} exists; use --force to overwrite", out.display()).into());
        }
        let name = a.name.clone().filter(|_| !many).unwrap_or_else(|| out.file_stem().and_then(|s| s.to_str()).unwrap_or(&stem).to_string());
        let decoded = decode_file(input)?;
        let mut img = RgbaImage::from_raw(decoded.image.width, decoded.image.height, decoded.image.data)?;
        if let Some(c) = &a.crop {
            let v: Vec<usize> = nums(c)?;
            if v.len() != 4 {
                return Err("--crop takes X,Y,W,H".into());
            }
            img = img.crop(v[0], v[1], v[2], v[3]);
        }
        let o = options(&a, dir, decoded.lossy)?;
        let started = std::time::Instant::now();
        let result = match slices(&a, &img, &o)? {
            Some(rects) => {
                let layout = a.tiles.map_or(Layout::Frames, |columns| Layout::Tiles { columns });
                pixelize_sheet(&img, &name, &rects, &o, layout)?
            }
            None => pixelize(&img, &name, &o)?,
        };
        let ms = started.elapsed().as_millis();
        result.sprite.save(&out)?;
        let s = &result.sprite;
        println!("{} -> {} ({}x{}, {} frames, {} colours, {ms} ms)", input.display(), out.display(), s.width, s.height, s.frame_count(), s.palette.len());
        for n in &result.notes {
            println!("  {n}");
        }
        if let Some(p) = &a.preview {
            let p = if many { p.join(format!("{stem}.png")) } else { p.clone() };
            preview(s, a.preview_scale).save_png(&p)?;
        }
    }
    Ok(())
}

/// All frames side by side, scaled up, on a light checkerboard.
fn preview(s: &pixelforge_core::Sprite, scale: usize) -> Image {
    let scale = scale.max(1);
    let n = s.frame_count();
    let mut out = Image::new(s.width * n * scale + (n - 1) * scale, s.height * scale);
    for y in 0..out.height {
        for x in 0..out.width {
            let c = if (x / 8 + y / 8) % 2 == 0 { 235 } else { 205 };
            out.put(x, y, [c, c, c, 255]);
        }
    }
    for f in 0..n {
        let img = composite(s, f, None);
        let ox = f * (s.width * scale + scale);
        for y in 0..out.height {
            for x in 0..s.width * scale {
                let p = img.pixel(x / scale, y / scale);
                if p[3] > 0 {
                    out.put(ox + x, y, p);
                }
            }
        }
    }
    out
}
