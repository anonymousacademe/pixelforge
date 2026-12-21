//! The illustration / pixel-styled / texture / true-pixels pipeline (FINDINGS §6): work copy →
//! grid → background mask → fit → cell colour → palette → cleanup → outline → sprite. Sheets
//! run every frame through one palette and one scale so animations don't flicker.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::background;
use super::colors::{self, RampLab};
use super::grid::{self, Grid};
use super::oklab::{self, Lab};
use super::pil;
use super::raster::{Plane, Rgb, RgbaImage, py_round};
use super::sheet::{self, Rect};
use super::sketch::{self, SketchBackground, SketchOptions};
use crate::color::{MAX_COLORS, Rgba, to_hex};
use crate::{Error, Result, Sprite};

/// What the source image is; decides the path through the pipeline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    /// A high-res flat illustration from a general model: median colour per cell.
    #[default]
    Illustration,
    /// "Pixel art" from a general model: soft, uneven pseudo-pixels. Detect the grid if the
    /// confidence gate allows, else like Illustration.
    PixelStyled,
    /// Ink on paper (the Python sketch mode, unchanged).
    Sketch,
    /// A fill texture for tiles: area mean per cell, best with ramp mapping.
    Texture,
    /// Already pixel art (e.g. from a pixel-native service), maybe upscaled by an integer:
    /// only palette lock and cleanup.
    TruePixels,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    /// Aspect-fit inside w×h, keeping the margin.
    Fit { w: usize, h: usize },
    /// Stretched to exactly w×h, edge to edge (tiles).
    Exact { w: usize, h: usize },
    /// One pixel per detected grid cell (falls back to 32×32 if no grid is found).
    Native,
    /// Output pixels per source pixel.
    Scale(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GridMode {
    /// Detect, and use it if confidence ≥ `min_conf` (default: 0.30 PNG, 0.45 JPEG).
    Auto { min_conf: Option<f32> },
    /// Given period and phase, in source pixels.
    Manual { period: f32, phase: (f32, f32) },
    Off,
}

/// A named dark → light run of palette colours; `weights` = share of pixels per step (empty =
/// even).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ramp {
    pub name: String,
    pub colors: Vec<Rgba>,
    #[serde(default)]
    pub weights: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaletteMode {
    /// Snap to these colours (the project palette).
    Lock(Vec<Rgba>),
    /// The image's own colours, at most `max`.
    Own { max: usize },
    /// Map onto material ramps by hue, steps by lightness rank.
    Ramps(Vec<Ramp>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Background {
    /// The image's alpha if it has one, else a flood from the border that follows gradients.
    #[default]
    Auto,
    /// Only the image's alpha.
    Alpha,
    /// Chroma key: colours within `tol` (OKLab distance, e.g. 0.1) of `color` are removed.
    Key { color: Rgba, tol: f32 },
    Keep,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outline {
    #[default]
    None,
    /// The palette's darkest colour.
    Darkest,
    Color(Rgba),
    /// Per outline pixel, a darker shade of the body colour next to it.
    Selective,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cleanup {
    /// Pixels matching none of their 4 neighbours take the neighbours' majority.
    pub orphans: bool,
    /// Islands (8-connected) smaller than this many pixels are removed; 0 = keep all.
    pub min_island: usize,
    /// Erode the subject mask by 1 source px so anti-aliased halo pixels don't survive.
    pub halo_erode: bool,
}

impl Default for Cleanup {
    fn default() -> Self {
        Cleanup { orphans: true, min_island: 0, halo_erode: true }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dither {
    #[default]
    None,
    Ordered2x2,
    FloydSteinberg,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PixelizeOptions {
    pub source: SourceKind,
    pub target: Target,
    pub grid: GridMode,
    pub palette: PaletteMode,
    pub background: Background,
    /// Transparent border kept around sprites (0 for tiles, which are always edge to edge).
    pub margin: usize,
    pub outline: Outline,
    pub cleanup: Cleanup,
    pub dither: Dither,
    /// OKLab contrast lift cap for locked palettes (0 = off).
    pub lift: f32,
    /// The source was lossy (JPEG): its 8×8 blocks look like a grid, so the grid gate is stricter.
    pub jpeg: bool,
}

impl Default for PixelizeOptions {
    fn default() -> Self {
        PixelizeOptions {
            source: SourceKind::Illustration,
            target: Target::Fit { w: 32, h: 32 },
            grid: GridMode::Auto { min_conf: None },
            palette: PaletteMode::Own { max: 16 },
            background: Background::Auto,
            margin: 1,
            outline: Outline::None,
            cleanup: Cleanup::default(),
            dither: Dither::None,
            lift: 1.25,
            jpeg: false,
        }
    }
}

/// How sheet frames are laid out in the sprite.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    /// One animation frame per slice.
    Frames,
    /// One frame, slices placed as tiles `columns` wide (the sprite gets a tile size).
    Tiles { columns: usize },
}

/// The grid that was found (or given), in source pixels, and whether it was used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridReport {
    pub grid: Grid,
    pub used: bool,
}

#[derive(Clone, Debug)]
pub struct Pixelized {
    pub sprite: Sprite,
    /// One line per stage decision (also stored in the sprite's notes).
    pub notes: Vec<String>,
    pub grid: Option<GridReport>,
}

/// Longest side of the work copy per frame; pixel-styled sources keep more for the grid.
const WORK_MAX: usize = 512;
const WORK_MAX_GRID: usize = 1024;
/// Largest output frame.
const MAX_SIDE: usize = 512;

/// Pixelize one image.
pub fn pixelize(img: &RgbaImage, name: &str, opts: &PixelizeOptions) -> Result<Pixelized> {
    if opts.source == SourceKind::Sketch {
        return sketch_path(img, name, opts);
    }
    pixelize_sheet(img, name, &[Rect::new(0, 0, img.width, img.height)], opts, Layout::Frames)
}

/// Sketch mode with the Python semantics, from the shared options.
fn sketch_path(img: &RgbaImage, name: &str, opts: &PixelizeOptions) -> Result<Pixelized> {
    let (width, height) = match opts.target {
        Target::Fit { w, h } | Target::Exact { w, h } => (Some(w), Some(h)),
        Target::Scale(f) => (Some(((img.width as f32 * f).round() as usize + 2).max(3)), None),
        Target::Native => (Some(32), None),
    };
    let palette = match &opts.palette {
        PaletteMode::Lock(p) => Some(p.clone()),
        PaletteMode::Ramps(r) => Some(r.iter().flat_map(|r| r.colors.clone()).collect()),
        PaletteMode::Own { .. } => None,
    };
    let darkest = |p: &[Rgba]| *p.iter().min_by(|a, b| sketch::luma([a[0], a[1], a[2]]).total_cmp(&sketch::luma([b[0], b[1], b[2]]))).unwrap();
    let outline = match opts.outline {
        Outline::None => None,
        Outline::Color(c) => Some(c),
        Outline::Darkest | Outline::Selective => Some(palette.as_deref().map_or([26, 28, 44, 255], darkest)),
    };
    let so = SketchOptions {
        width,
        height,
        palette,
        max_colors: match opts.palette {
            PaletteMode::Own { max } => max,
            _ => 16,
        },
        outline,
        background: if opts.background == Background::Keep { SketchBackground::Keep } else { SketchBackground::Auto },
    };
    let (mut sprite, notes) = sketch::pixelize_sketch(img, name, &so)?;
    set_notes(&mut sprite, &notes);
    Ok(Pixelized { sprite, notes, grid: None })
}

fn set_notes(sprite: &mut Sprite, notes: &[String]) {
    sprite.extra.insert("notes".into(), format!("pixelized: {}", notes.join("; ")).into());
}

/// The work copy: alpha-aware area downscale (premultiplied, Pillow's box filter per channel).
fn downscale(img: &RgbaImage, w: usize, h: usize) -> RgbaImage {
    if (w, h) == (img.width, img.height) {
        return img.clone();
    }
    let plane = |f: &dyn Fn(&[u8; 4]) -> u8| Plane { w: img.width, h: img.height, v: img.data.as_chunks::<4>().0.iter().map(f).collect() };
    let premul = |c: usize| move |p: &[u8; 4]| ((p[c] as u32 * p[3] as u32 + 127) / 255) as u8;
    let planes = [plane(&premul(0)), plane(&premul(1)), plane(&premul(2)), plane(&|p| p[3])].map(|p| pil::resize_box(&p, w, h));
    let mut out = RgbaImage::new(w, h);
    for i in 0..w * h {
        let a = planes[3].v[i];
        let un = |c: usize| if a == 0 { 0 } else { ((planes[c].v[i] as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8 };
        out.data[i * 4..i * 4 + 4].copy_from_slice(&[un(0), un(1), un(2), a]);
    }
    out
}

/// The upscale factor of exact pixel art: GCD of all run lengths, checked by every k×k block
/// being one colour. None if the image isn't exact pixel art.
pub fn integer_scale(img: &RgbaImage) -> Option<usize> {
    fn gcd(a: usize, b: usize) -> usize {
        if b == 0 { a } else { gcd(b, a % b) }
    }
    let (w, h) = (img.width, img.height);
    let mut g = 0;
    for y in 0..h {
        let mut run = 1;
        for x in 1..w {
            if img.pixel(x, y) == img.pixel(x - 1, y) {
                run += 1;
            } else {
                g = gcd(g, run);
                run = 1;
            }
        }
        g = gcd(g, run);
    }
    for x in 0..w {
        let mut run = 1;
        for y in 1..h {
            if img.pixel(x, y) == img.pixel(x, y - 1) {
                run += 1;
            } else {
                g = gcd(g, run);
                run = 1;
            }
        }
        g = gcd(g, run);
    }
    let k = g.max(1);
    if w % k != 0 || h % k != 0 {
        return None;
    }
    let exact = (0..h).all(|y| (0..w).all(|x| img.pixel(x, y) == img.pixel(x / k * k, y / k * k)));
    exact.then_some(k)
}

/// True if the image has at most `n` distinct colours (pixel art does; photos and AI images
/// have thousands).
fn few_colours(img: &RgbaImage, n: usize) -> bool {
    let mut seen = std::collections::HashSet::new();
    img.data.as_chunks::<4>().0.iter().all(|p| {
        seen.insert(*p);
        seen.len() <= n
    })
}

/// A cell grid over the work image: cell i spans [x0 + i·cw, x0 + (i+1)·cw).
#[derive(Clone, Copy, Debug)]
struct CellGrid {
    x0: f64,
    y0: f64,
    cw: f64,
    ch: f64,
    cols: usize,
    rows: usize,
}

#[derive(Clone, Copy, Debug)]
struct Cell {
    /// Median (or mean, for textures) in OKLab.
    lab: Lab,
    /// The real source colour closest to it.
    rgb: Rgb,
}

struct Work {
    img: RgbaImage,
    lab: Vec<Lab>,
    mask: Plane,
}

impl Work {
    fn rgb(&self, i: usize) -> Rgb {
        [self.img.data[i * 4], self.img.data[i * 4 + 1], self.img.data[i * 4 + 2]]
    }
}

fn span(start: f64, size: f64, lo: usize, hi: usize) -> (usize, usize) {
    let a = py_round(start).clamp(lo as i64, hi as i64) as usize;
    let b = py_round(start + size).clamp(lo as i64, hi as i64) as usize;
    (a, b.max(a + 1).min(hi.max(a + 1)))
}

/// Colour of every cell. `central`: sample only the middle half of each cell (pseudo-pixels'
/// blurred borders are ignored, which is what makes grid recovery exact). Pixels outside
/// `bounds` (the frame) count as transparent.
fn sample(work: &Work, g: &CellGrid, bounds: Rect, central: bool, texture: bool) -> Vec<Vec<Option<Cell>>> {
    let (bx1, by1) = (bounds.x + bounds.w, bounds.y + bounds.h);
    let w = work.img.width;
    let median = |v: &mut Vec<f32>| {
        v.sort_by(f32::total_cmp);
        let n = v.len();
        if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
    };
    (0..g.rows)
        .map(|r| {
            (0..g.cols)
                .map(|c| {
                    let (x, y) = (g.x0 + c as f64 * g.cw, g.y0 + r as f64 * g.ch);
                    let (xa, xb) = span(x, g.cw, bounds.x, bx1);
                    let (ya, yb) = span(y, g.ch, bounds.y, by1);
                    let full_area = (g.cw.round().max(1.0) * g.ch.round().max(1.0)).max(((xb - xa) * (yb - ya)) as f64);
                    let pix = |x0: usize, x1: usize, y0: usize, y1: usize| -> Vec<usize> {
                        (y0..y1).flat_map(|yy| (x0..x1).map(move |xx| yy * w + xx)).filter(|&i| texture || work.mask.v[i] != 0).collect()
                    };
                    let all = pix(xa, xb, ya, yb);
                    if all.is_empty() || (!texture && (all.len() as f64) < 0.5 * full_area) {
                        return None;
                    }
                    if texture {
                        let mean: Lab = std::array::from_fn(|k| all.iter().map(|&i| work.lab[i][k]).sum::<f32>() / all.len() as f32);
                        return Some(Cell { lab: mean, rgb: oklab::to_rgb(mean) });
                    }
                    let mut px = if central {
                        let (ca, cb) = span(x + 0.25 * g.cw, 0.5 * g.cw, bounds.x, bx1);
                        let (ra, rb) = span(y + 0.25 * g.ch, 0.5 * g.ch, bounds.y, by1);
                        pix(ca, cb, ra, rb)
                    } else {
                        vec![]
                    };
                    if px.is_empty() {
                        px = all;
                    }
                    let lab: Lab = std::array::from_fn(|k| median(&mut px.iter().map(|&i| work.lab[i][k]).collect()));
                    let best = *px.iter().min_by(|&&a, &&b| oklab::dist2(work.lab[a], lab).total_cmp(&oklab::dist2(work.lab[b], lab))).unwrap();
                    Some(Cell { lab, rgb: work.rgb(best) })
                })
                .collect()
        })
        .collect()
}

fn bbox_in(mask: &Plane, r: Rect) -> Option<Rect> {
    let mut b: Option<(usize, usize, usize, usize)> = None;
    for y in r.y..r.y + r.h {
        for x in r.x..r.x + r.w {
            if mask.at(x, y) != 0 {
                b = Some(match b {
                    None => (x, y, x + 1, y + 1),
                    Some((a, c, d, e)) => (a.min(x), c.min(y), d.max(x + 1), e.max(y + 1)),
                });
            }
        }
    }
    b.map(|(x0, y0, x1, y1)| Rect::new(x0, y0, x1 - x0, y1 - y0))
}

/// Python's aspect fit: content cols×rows inside aw×ah.
fn fit(bw: f64, bh: f64, aw: usize, ah: usize) -> (usize, usize) {
    let ratio = bh / bw;
    if aw as f64 * ratio <= ah as f64 {
        (aw, (py_round(aw as f64 * ratio).max(1) as usize).min(ah))
    } else {
        ((py_round(ah as f64 / ratio).max(1) as usize).min(aw), ah)
    }
}

/// Prepare the work copy and the subject mask (stages 1 and 3).
fn prepare(img: &RgbaImage, f: f64, opts: &PixelizeOptions, tile: bool, exact_pixels: bool, notes: &mut Vec<String>) -> Result<Work> {
    let (w, h) = ((img.width as f64 * f).round().max(1.0) as usize, (img.height as f64 * f).round().max(1.0) as usize);
    let work = downscale(img, w, h);
    if (w, h) != (img.width, img.height) {
        notes.push(format!("work copy {w}x{h}"));
    }
    let lab: Vec<Lab> = work.data.as_chunks::<4>().0.iter().map(|p| oklab::from_rgb([p[0], p[1], p[2]])).collect();
    let has_alpha = img.has_alpha();
    let alpha = || Plane { w, h, v: work.data.as_chunks::<4>().0.iter().map(|p| if p[3] >= 128 { 255 } else { 0 }).collect() };
    let mask = if tile || opts.background == Background::Keep {
        if has_alpha && !tile { alpha() } else { Plane::new(w, h, 255) }
    } else if has_alpha && matches!(opts.background, Background::Auto | Background::Alpha) {
        notes.push("background from the image's alpha".into());
        alpha()
    } else {
        let m = match opts.background {
            Background::Key { color, tol } => background::key(&lab, w, h, oklab::from_rgb([color[0], color[1], color[2]]), tol),
            Background::Alpha => {
                notes.push("image has no alpha; background kept".into());
                Plane::new(w, h, 255)
            }
            _ => background::gradient_flood(&lab, w, h, background::STEP, background::FAR),
        };
        let m = if exact_pixels { m } else { background::tidy(&m, opts.cleanup.halo_erode) };
        let removed = m.v.iter().filter(|&&v| v == 0).count();
        notes.push(format!("background removed ({:.0}% of pixels)", 100.0 * removed as f64 / (w * h) as f64));
        m
    };
    Ok(Work { img: work, lab, mask })
}

/// Pixelize the given slices of one image into one sprite: one palette and one cell size for
/// every slice, so frames don't flicker and tiles match.
pub fn pixelize_sheet(img: &RgbaImage, name: &str, rects: &[Rect], opts: &PixelizeOptions, layout: Layout) -> Result<Pixelized> {
    if rects.is_empty() {
        return Err(Error::Invalid("no slices to pixelize".into()));
    }
    if opts.source == SourceKind::Sketch {
        // Sketch mode is single-image; run it per slice and stack the frames.
        return sketch_sheet(img, name, rects, opts, layout);
    }
    let mut notes = Vec::new();
    let tile = matches!(opts.target, Target::Exact { .. }) || opts.source == SourceKind::Texture;
    let margin = if tile { 0 } else { opts.margin };

    // 1. Exact pixel art is downscaled to its true pixels; everything else gets a work copy.
    let mut kind = opts.source;
    let mut src = std::borrow::Cow::Borrowed(img);
    let mut f = 1.0;
    let mut exact_pixels = false;
    if kind == SourceKind::TruePixels {
        match integer_scale(img) {
            Some(k) if k > 1 || (img.width.max(img.height) <= MAX_SIDE && few_colours(img, 256)) => {
                if k > 1 {
                    let mut small = RgbaImage::new(img.width / k, img.height / k);
                    for y in 0..small.height {
                        for x in 0..small.width {
                            small.put(x, y, img.pixel(x * k, y * k));
                        }
                    }
                    src = std::borrow::Cow::Owned(small);
                    notes.push(format!("exact pixel art at {k}x; downscaled to {}x{}", img.width / k, img.height / k));
                }
                f = 1.0 / k as f64;
                exact_pixels = true;
            }
            _ => {
                notes.push("not exact pixel art; treating it as pixel-styled".into());
                kind = SourceKind::PixelStyled;
            }
        }
    }
    let longest = rects.iter().map(|r| r.w.max(r.h)).max().unwrap();
    let wants_grid = kind == SourceKind::PixelStyled && !tile && opts.grid != GridMode::Off;
    if !exact_pixels {
        let cap = if wants_grid { WORK_MAX_GRID } else { WORK_MAX };
        f = (cap as f64 / longest as f64).min(1.0);
    }
    let wf = if exact_pixels { 1.0 } else { f };
    let work = prepare(&src, wf, opts, tile, exact_pixels, &mut notes)?;
    let (ww, wh) = (work.img.width, work.img.height);
    let frames: Vec<Rect> = rects.iter().map(|r| r.scaled(f).clip(ww, wh)).collect();

    // 2. Grid.
    let mut report = None;
    let mut grid_used: Option<Grid> = None;
    if wants_grid {
        let found = match opts.grid {
            GridMode::Manual { period, phase } => {
                Some(Grid { period: period * f as f32, phase: (phase.0 * f as f32, phase.1 * f as f32), confidence: 1.0 })
            }
            _ => grid::detect_rgba(&work.img.data, ww, wh, opts.jpeg),
        };
        if let Some(g) = found {
            let gate = match opts.grid {
                GridMode::Auto { min_conf: Some(c) } => c,
                GridMode::Manual { .. } => 0.0,
                _ if opts.jpeg => 0.45,
                _ => 0.30,
            };
            let used = g.confidence >= gate && g.period >= 2.0;
            let in_src = Grid { period: g.period / f as f32, phase: (g.phase.0 / f as f32, g.phase.1 / f as f32), confidence: g.confidence };
            notes.push(format!(
                "grid {:.2}px conf {:.2} -> {}",
                in_src.period,
                g.confidence,
                if used { "native grid" } else { "target size" }
            ));
            report = Some(GridReport { grid: in_src, used });
            if used {
                grid_used = Some(g);
            }
        } else {
            notes.push("image too small for grid detection".into());
        }
    }

    // 3-4. Subject box per frame, then the cell grid.
    let boxes: Vec<Rect> = frames
        .iter()
        .enumerate()
        .map(|(i, r)| if tile { Ok(*r) } else { bbox_in(&work.mask, *r).ok_or_else(|| Error::Invalid(format!("slice {} is empty after removing the background", i + 1))) })
        .collect::<Result<_>>()?;
    let multi = frames.len() > 1;
    let target = match (opts.target, grid_used) {
        (Target::Native, None) if !exact_pixels => {
            notes.push("no grid found; fitting to 32x32".into());
            Target::Fit { w: 32, h: 32 }
        }
        (t, _) => t,
    };
    let grids: Vec<CellGrid> = match (target, grid_used) {
        (Target::Exact { w, h }, _) => boxes.iter().map(|b| CellGrid { x0: b.x as f64, y0: b.y as f64, cw: b.w as f64 / w as f64, ch: b.h as f64 / h as f64, cols: w, rows: h }).collect(),
        (_, Some(g)) => {
            let p = g.period as f64;
            let (ox, oy) = (grid::origin(g.phase.0, g.period), grid::origin(g.phase.1, g.period));
            boxes
                .iter()
                .map(|b| {
                    // Cells at least half inside the subject's box.
                    let i0 = ((b.x as f64 - ox) / p + 0.5).floor();
                    let i1 = (((b.x + b.w) as f64 - ox) / p - 0.5).ceil().max(i0 + 1.0);
                    let j0 = ((b.y as f64 - oy) / p + 0.5).floor();
                    let j1 = (((b.y + b.h) as f64 - oy) / p - 0.5).ceil().max(j0 + 1.0);
                    CellGrid { x0: ox + i0 * p, y0: oy + j0 * p, cw: p, ch: p, cols: (i1 - i0) as usize, rows: (j1 - j0) as usize }
                })
                .collect()
        }
        _ if exact_pixels => boxes.iter().map(|b| CellGrid { x0: b.x as f64, y0: b.y as f64, cw: 1.0, ch: 1.0, cols: b.w, rows: b.h }).collect(),
        (Target::Fit { w, h }, None) => {
            let (aw, ah) = (w.saturating_sub(2 * margin), h.saturating_sub(2 * margin));
            if aw < 1 || ah < 1 {
                return Err(Error::Invalid(format!("target {w}x{h} leaves no room inside a {margin}px margin")));
            }
            if !multi {
                let b = boxes[0];
                let (cols, rows) = fit(b.w as f64, b.h as f64, aw, ah);
                vec![CellGrid { x0: b.x as f64, y0: b.y as f64, cw: b.w as f64 / cols as f64, ch: b.h as f64 / rows as f64, cols, rows }]
            } else {
                // One scale for every frame: the one that fits the biggest.
                let s = boxes.iter().map(|b| (b.w as f64 / aw as f64).max(b.h as f64 / ah as f64)).fold(0.0, f64::max);
                boxes.iter().map(|b| centred(b, s, aw, ah)).collect()
            }
        }
        (Target::Scale(sc), None) => {
            let s = f / sc.max(1e-3) as f64;
            boxes.iter().map(|b| centred(b, s, MAX_SIDE, MAX_SIDE)).collect()
        }
        (Target::Native, None) => unreachable!(),
    };
    let max_cols = grids.iter().map(|g| g.cols).max().unwrap();
    let max_rows = grids.iter().map(|g| g.rows).max().unwrap();
    let (sw, sh) = match target {
        Target::Fit { w, h } | Target::Exact { w, h } if grid_used.is_none() || tile => (w, h),
        _ => (max_cols + 2 * margin, max_rows + 2 * margin),
    };
    if sw > MAX_SIDE || sh > MAX_SIDE || sw == 0 || sh == 0 {
        return Err(Error::Invalid(format!("result would be {sw}x{sh}; the limit is {MAX_SIDE}x{MAX_SIDE}")));
    }
    let g0 = grids[0];
    notes.push(format!("{} cells of {:.2}x{:.2} source px in {sw}x{sh}", if multi { "up to".to_string() + &format!(" {max_cols}x{max_rows}") } else { format!("{}x{}", g0.cols, g0.rows) }, g0.cw / f, g0.ch / f));

    // 5. Cell colours.
    let texture = kind == SourceKind::Texture;
    let cells: Vec<Vec<Vec<Option<Cell>>>> = grids.iter().zip(&frames).map(|(g, fr)| sample(&work, g, *fr, grid_used.is_some(), texture)).collect();

    // 6. Palette.
    let (palette, mut indexed, ramps_info) = palette_stage(&cells, opts, exact_pixels, &mut notes)?;

    // 7. Cleanup.
    let (mut orphans, mut islands) = (0, 0);
    for grid in indexed.iter_mut() {
        if opts.cleanup.orphans {
            orphans += sketch::clean_orphans(grid, false);
        }
        if opts.cleanup.min_island > 1 {
            islands += remove_islands(grid, opts.cleanup.min_island);
        }
    }
    if orphans > 0 {
        notes.push(format!("{orphans} orphans cleaned"));
    }
    if islands > 0 {
        notes.push(format!("{islands} small islands removed"));
    }

    // Place each frame: centred, or on a shared baseline for animation frames.
    let mut palette = palette;
    let mut canvases: Vec<Vec<Vec<Option<usize>>>> = indexed
        .iter()
        .map(|grid| {
            let (rows, cols) = (grid.len(), grid[0].len());
            let ox = (sw.saturating_sub(cols)) / 2;
            let oy = if multi && layout == Layout::Frames && !tile { sh.saturating_sub(margin + rows) } else { sh.saturating_sub(rows) / 2 };
            let mut canvas = vec![vec![None; sw]; sh];
            for (y, row) in grid.iter().enumerate() {
                for (x, &v) in row.iter().enumerate() {
                    if oy + y < sh && ox + x < sw {
                        canvas[oy + y][ox + x] = v;
                    }
                }
            }
            canvas
        })
        .collect();

    // 8. Outline.
    if !tile && opts.outline != Outline::None {
        let labs: Vec<Lab> = palette.iter().map(|c| oklab::from_rgb(*c)).collect();
        let darkest = (0..palette.len()).min_by(|&a, &b| labs[a][0].total_cmp(&labs[b][0])).unwrap();
        match opts.outline {
            Outline::Darkest => {
                canvases.iter_mut().for_each(|c| sketch::outline(c, darkest));
                notes.push(format!("outline {}", to_hex(rgba(palette[darkest]))));
            }
            Outline::Color(c) => {
                let rgb = [c[0], c[1], c[2]];
                let i = palette.iter().position(|p| *p == rgb).unwrap_or_else(|| {
                    palette.push(rgb);
                    palette.len() - 1
                });
                canvases.iter_mut().for_each(|c| sketch::outline(c, i));
                notes.push(format!("outline {}", to_hex(c)));
            }
            Outline::Selective => {
                let may_add = matches!(opts.palette, PaletteMode::Own { .. });
                for c in canvases.iter_mut() {
                    selective_outline(c, &mut palette, ramps_info.as_deref(), may_add);
                }
                notes.push("selective outline (darker shade of each edge colour)".into());
            }
            Outline::None => {}
        }
    }

    // 9. Emit.
    let lock = matches!(&opts.palette, PaletteMode::Lock(p) if p.len() <= MAX_COLORS && palette.len() == p.len());
    let mut used: Vec<usize> = canvases.iter().flatten().flatten().flatten().copied().collect();
    used.sort();
    used.dedup();
    notes.push(format!("{} palette colours used", used.len()));
    let (final_pal, remap): (Vec<Rgb>, HashMap<usize, u8>) = if lock {
        (palette.clone(), (0..palette.len()).map(|i| (i, i as u8 + 1)).collect())
    } else {
        let mut order = used.clone();
        order.sort_by(|&a, &b| oklab::from_rgb(palette[a])[0].total_cmp(&oklab::from_rgb(palette[b])[0]));
        (order.iter().map(|&i| palette[i]).collect(), order.iter().enumerate().map(|(n, &i)| (i, n as u8 + 1)).collect())
    };
    if final_pal.len() > MAX_COLORS {
        return Err(Error::Invalid(format!("result has {} colours; the limit is {MAX_COLORS}", final_pal.len())));
    }
    let to_px = |c: &Vec<Vec<Option<usize>>>| -> Vec<u8> { c.iter().flatten().map(|v| v.map_or(0, |i| remap[&i])).collect() };
    let pal_rgba: Vec<Rgba> = final_pal.iter().map(|&c| rgba(c)).collect();
    let mut sprite = match layout {
        Layout::Frames => super::new_sprite(name, sw, sh, pal_rgba, canvases.iter().map(to_px).collect()),
        Layout::Tiles { columns } => {
            let columns = columns.clamp(1, canvases.len());
            let rows = canvases.len().div_ceil(columns);
            let (tw, th) = (sw * columns, sh * rows);
            let mut px = vec![0u8; tw * th];
            for (n, c) in canvases.iter().enumerate() {
                let (cx, cy) = ((n % columns) * sw, (n / columns) * sh);
                for (y, row) in c.iter().enumerate() {
                    for (x, v) in row.iter().enumerate() {
                        px[(cy + y) * tw + cx + x] = v.map_or(0, |i| remap[&i]);
                    }
                }
            }
            let mut s = super::new_sprite(name, tw, th, pal_rgba, vec![px]);
            s.tile_size = Some([sw, sh]);
            s
        }
    };
    if multi {
        notes.push(format!("{} slices, one palette", frames.len()));
    }
    set_notes(&mut sprite, &notes);
    Ok(Pixelized { sprite, notes, grid: report })
}

/// A cell grid of cell size `s` centred on box `b`, at most `aw`×`ah` cells.
fn centred(b: &Rect, s: f64, aw: usize, ah: usize) -> CellGrid {
    let cols = (py_round(b.w as f64 / s).max(1) as usize).min(aw);
    let rows = (py_round(b.h as f64 / s).max(1) as usize).min(ah);
    CellGrid {
        x0: b.x as f64 + (b.w as f64 - cols as f64 * s) / 2.0,
        y0: b.y as f64 + (b.h as f64 - rows as f64 * s) / 2.0,
        cw: s,
        ch: s,
        cols,
        rows,
    }
}

fn rgba(c: Rgb) -> Rgba {
    [c[0], c[1], c[2], 255]
}

type Indexed = Vec<Vec<Option<usize>>>;
/// Palette (sRGB), each frame as palette indices, and the ramps as index runs if ramps were used.
type PaletteResult = (Vec<Rgb>, Vec<Indexed>, Option<Vec<Vec<usize>>>);

/// Stage 6: palette colours (sRGB) and each frame's cells as palette indices. Also returns the
/// ramps as index runs (for the selective outline), when ramps are used.
fn palette_stage(cells: &[Vec<Vec<Option<Cell>>>], opts: &PixelizeOptions, exact: bool, notes: &mut Vec<String>) -> Result<PaletteResult> {
    let all: Vec<Cell> = cells.iter().flatten().flatten().flatten().copied().collect();
    if all.is_empty() {
        return Err(Error::Invalid("nothing left to pixelize".into()));
    }
    // Rebuild the frames' shape from one value per opaque cell (same order as `all`).
    let shape = |vals: &[Lab]| -> Vec<Vec<Vec<Option<Lab>>>> {
        let mut it = vals.iter();
        cells.iter().map(|fr| fr.iter().map(|row| row.iter().map(|c| c.as_ref().map(|_| *it.next().unwrap())).collect()).collect()).collect()
    };
    let assign = |labs: &[Lab], pal: &[Lab]| -> Vec<Indexed> {
        shape(labs)
            .iter()
            .map(|grid| {
                let idx = match opts.dither {
                    Dither::None => return grid.iter().map(|row| row.iter().map(|c| c.map(|c| oklab::nearest(c, pal))).collect()).collect(),
                    Dither::FloydSteinberg => colors::floyd_steinberg(grid, pal),
                    Dither::Ordered2x2 => colors::ordered2x2(grid, pal),
                };
                grid.iter().zip(idx).map(|(row, ir)| row.iter().zip(ir).map(|(c, i)| c.map(|_| i)).collect()).collect()
            })
            .collect()
    };
    match &opts.palette {
        PaletteMode::Lock(pal) => {
            if pal.is_empty() {
                return Err(Error::Invalid("the locked palette is empty".into()));
            }
            let pal_rgb: Vec<Rgb> = pal.iter().map(|c| [c[0], c[1], c[2]]).collect();
            let pal_lab: Vec<Lab> = pal_rgb.iter().map(|&c| oklab::from_rgb(c)).collect();
            // Exact pixel art keeps its colours as they are; the rest gets the lift.
            let mut labs: Vec<Lab> = all.iter().map(|c| if exact { oklab::from_rgb(c.rgb) } else { c.lab }).collect();
            if !exact && opts.lift > 0.0 {
                colors::lift(&mut labs, opts.lift);
                notes.push(format!("lift up to x{:.2}", opts.lift));
            }
            notes.push(format!("snapped to {} palette colours (OKLab)", pal.len()));
            Ok((pal_rgb, assign(&labs, &pal_lab), None))
        }
        PaletteMode::Own { max } => {
            let k = (*max).clamp(1, MAX_COLORS);
            let labs: Vec<Lab> = all.iter().map(|c| oklab::from_rgb(c.rgb)).collect();
            let back: HashMap<[u32; 3], Rgb> = labs.iter().zip(&all).map(|(l, c)| (l.map(f32::to_bits), c.rgb)).collect();
            let cent = colors::kmeans(&labs, k, 20);
            let pal_rgb: Vec<Rgb> = cent.iter().map(|c| back[&c.map(f32::to_bits)]).collect();
            notes.push(format!("{} own colours (OKLab k-means)", pal_rgb.len()));
            Ok((pal_rgb, assign(&labs, &cent), None))
        }
        PaletteMode::Ramps(ramps) => {
            let ramps: Vec<&Ramp> = ramps.iter().filter(|r| !r.colors.is_empty()).collect();
            if ramps.is_empty() {
                return Err(Error::Invalid("no ramps given".into()));
            }
            let rl: Vec<RampLab> = ramps
                .iter()
                .map(|r| RampLab { colors: r.colors.iter().map(|c| oklab::from_rgb([c[0], c[1], c[2]])).collect(), weights: r.weights.clone() })
                .collect();
            let labs: Vec<Lab> = all.iter().map(|c| c.lab).collect();
            let steps = colors::ramp_map(&labs, &rl);
            let mut offsets = vec![0];
            for r in &ramps {
                offsets.push(offsets.last().unwrap() + r.colors.len());
            }
            let pal_rgb: Vec<Rgb> = ramps.iter().flat_map(|r| r.colors.iter().map(|c| [c[0], c[1], c[2]])).collect();
            let mut it = steps.iter();
            let idx = cells
                .iter()
                .map(|fr| {
                    fr.iter()
                        .map(|row| {
                            row.iter()
                                .map(|c| {
                                    c.as_ref().map(|_| {
                                        let (r, s) = *it.next().unwrap();
                                        offsets[r] + s
                                    })
                                })
                                .collect()
                        })
                        .collect()
                })
                .collect();
            let runs = (0..ramps.len()).map(|r| (offsets[r]..offsets[r + 1]).collect()).collect();
            let names: Vec<&str> = ramps.iter().map(|r| r.name.as_str()).collect();
            notes.push(format!("ramp-mapped onto {}", names.join(", ")));
            Ok((pal_rgb, idx, Some(runs)))
        }
    }
}

/// Remove 8-connected islands of fewer than `min` opaque pixels.
fn remove_islands(grid: &mut [Vec<Option<usize>>], min: usize) -> usize {
    let (h, w) = (grid.len(), grid[0].len());
    let mut seen = vec![vec![false; w]; h];
    let mut removed = 0;
    for y in 0..h {
        for x in 0..w {
            if seen[y][x] || grid[y][x].is_none() {
                continue;
            }
            let mut comp = vec![(x, y)];
            seen[y][x] = true;
            let mut i = 0;
            while i < comp.len() {
                let (cx, cy) = comp[i];
                i += 1;
                for dy in -1isize..=1 {
                    for dx in -1isize..=1 {
                        let (nx, ny) = (cx as isize + dx, cy as isize + dy);
                        if nx >= 0 && ny >= 0 && (nx as usize) < w && (ny as usize) < h && !seen[ny as usize][nx as usize] && grid[ny as usize][nx as usize].is_some() {
                            seen[ny as usize][nx as usize] = true;
                            comp.push((nx as usize, ny as usize));
                        }
                    }
                }
            }
            if comp.len() < min {
                removed += 1;
                for (cx, cy) in comp {
                    grid[cy][cx] = None;
                }
            }
        }
    }
    removed
}

/// Outline where each outline pixel is a darker shade of the body colour beside it: the darkest
/// step of its ramp when ramps are used, else the palette colour closest to a darkened copy of
/// it (adding that copy, for an own palette, if nothing is darker and room is left).
fn selective_outline(canvas: &mut [Vec<Option<usize>>], palette: &mut Vec<Rgb>, ramps: Option<&[Vec<usize>]>, may_add: bool) {
    let (h, w) = (canvas.len(), canvas[0].len());
    let mut shade: HashMap<usize, usize> = HashMap::new();
    let mut add = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if canvas[y][x].is_some() {
                continue;
            }
            let mut votes: Vec<(usize, usize)> = Vec::new();
            for (dx, dy) in [(0isize, -1isize), (-1, 0), (1, 0), (0, 1)] {
                let (nx, ny) = (x as isize + dx, y as isize + dy);
                if nx < 0 || ny < 0 || nx as usize >= w || ny as usize >= h {
                    continue;
                }
                if let Some(v) = canvas[ny as usize][nx as usize] {
                    match votes.iter_mut().find(|e| e.0 == v) {
                        Some(e) => e.1 += 1,
                        None => votes.push((v, 1)),
                    }
                }
            }
            if let Some(&(body, _)) = votes.iter().fold(None, |b: Option<&(usize, usize)>, e| match b {
                Some(b) if b.1 >= e.1 => Some(b),
                _ => Some(e),
            }) {
                add.push((x, y, body));
            }
        }
    }
    for (x, y, body) in add {
        let s = *shade.entry(body).or_insert_with(|| {
            if let Some(run) = ramps.and_then(|r| r.iter().find(|run| run.contains(&body))) {
                return run[0];
            }
            let labs: Vec<Lab> = palette.iter().map(|c| oklab::from_rgb(*c)).collect();
            let b = labs[body];
            let target: Lab = [b[0] * 0.55, b[1] * 0.8, b[2] * 0.8];
            let darker: Vec<usize> = (0..labs.len()).filter(|&i| labs[i][0] < b[0] - 0.08).collect();
            let score = |i: usize| 4.0 * ((labs[i][1] - target[1]).powi(2) + (labs[i][2] - target[2]).powi(2)) + (labs[i][0] - target[0]).powi(2);
            match darker.into_iter().min_by(|&a, &c| score(a).total_cmp(&score(c))) {
                Some(i) => i,
                None if may_add && palette.len() < MAX_COLORS => {
                    palette.push(oklab::to_rgb(target));
                    palette.len() - 1
                }
                None => (0..labs.len()).min_by(|&a, &c| labs[a][0].total_cmp(&labs[c][0])).unwrap(),
            }
        });
        canvas[y][x] = Some(s);
    }
}

/// Sketch mode over several slices: each slice through the Python-compatible path, frames
/// stacked (they keep their own palettes merged, so colours may shift a little between frames).
fn sketch_sheet(img: &RgbaImage, name: &str, rects: &[Rect], opts: &PixelizeOptions, layout: Layout) -> Result<Pixelized> {
    let mut parts = Vec::new();
    for r in rects {
        parts.push(sketch_path(&img.crop(r.x, r.y, r.w, r.h), name, opts)?);
    }
    let (sw, sh) = (parts.iter().map(|p| p.sprite.width).max().unwrap(), parts.iter().map(|p| p.sprite.height).max().unwrap());
    let mut palette: Vec<Rgba> = Vec::new();
    let mut frames = Vec::new();
    for p in &parts {
        let s = &p.sprite;
        let mut px = vec![0u8; sw * sh];
        let (ox, oy) = ((sw - s.width) / 2, sh - s.height);
        for y in 0..s.height {
            for x in 0..s.width {
                let v = s.cels[0][0].pixels[y * s.width + x];
                if v == 0 {
                    continue;
                }
                let c = s.palette[v as usize - 1];
                let i = palette.iter().position(|&q| q == c).unwrap_or_else(|| {
                    palette.push(c);
                    palette.len() - 1
                });
                px[(oy + y) * sw + ox + x] = i as u8 + 1;
            }
        }
        frames.push(px);
    }
    if palette.len() > MAX_COLORS {
        return Err(Error::Invalid(format!("slices use {} colours together; the limit is {MAX_COLORS}", palette.len())));
    }
    let notes: Vec<String> = parts.iter().enumerate().flat_map(|(i, p)| p.notes.iter().map(move |n| format!("slice {}: {n}", i + 1))).collect();
    let mut sprite = match layout {
        Layout::Frames => super::new_sprite(name, sw, sh, palette, frames),
        Layout::Tiles { columns } => {
            let columns = columns.clamp(1, frames.len());
            let rows = frames.len().div_ceil(columns);
            let mut px = vec![0u8; sw * columns * sh * rows];
            for (n, f) in frames.iter().enumerate() {
                let (cx, cy) = ((n % columns) * sw, (n / columns) * sh);
                for y in 0..sh {
                    px[(cy + y) * sw * columns + cx..][..sw].copy_from_slice(&f[y * sw..(y + 1) * sw]);
                }
            }
            let mut s = super::new_sprite(name, sw * columns, sh * rows, palette, vec![px]);
            s.tile_size = Some([sw, sh]);
            s
        }
    };
    set_notes(&mut sprite, &notes);
    Ok(Pixelized { sprite, notes, grid: None })
}

/// Slice a sheet on its transparent gutters (or the backdrop the background stage removes).
/// Returns rectangles in source pixels, row-major.
pub fn auto_slice(img: &RgbaImage, opts: &PixelizeOptions, min_gap: usize) -> Result<Vec<Rect>> {
    let f = (2048.0 / img.width.max(img.height) as f64).min(1.0);
    let mut notes = Vec::new();
    let mut o = opts.clone();
    if o.background == Background::Keep {
        o.background = Background::Auto;
    }
    o.cleanup.halo_erode = false;
    let work = prepare(img, f, &o, false, false, &mut notes)?;
    let gap = ((min_gap as f64 * f).round() as usize).max(1);
    Ok(sheet::gutter_rects(&work.mask, gap)
        .into_iter()
        .map(|r| r.scaled(1.0 / f).clip(img.width, img.height))
        .collect())
}

/// The work copy with the background stage applied (removed pixels transparent), for previews.
pub fn cutout(img: &RgbaImage, opts: &PixelizeOptions) -> Result<RgbaImage> {
    let tile = matches!(opts.target, Target::Exact { .. }) || opts.source == SourceKind::Texture;
    let cap = if opts.source == SourceKind::PixelStyled { WORK_MAX_GRID } else { WORK_MAX };
    let f = (cap as f64 / img.width.max(img.height) as f64).min(1.0);
    let work = prepare(img, f, opts, tile, false, &mut Vec::new())?;
    let mut out = work.img;
    for (i, &m) in work.mask.v.iter().enumerate() {
        if m == 0 {
            out.data[i * 4 + 3] = 0;
        }
    }
    Ok(out)
}
