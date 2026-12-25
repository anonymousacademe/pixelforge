//! `pixelforge-cli assets sheet`: a review sheet of a set of assets in one PNG. One labelled row
//! per asset: a character's first frame of every animation, a sprite's frames, and for a
//! tileset its base tile and a small painted patch of each terrain.

use std::path::Path;

use pixelforge_core::assets::{Asset, AssetKind};
use pixelforge_core::autotile::reduce_mask;
use pixelforge_core::{Rgba, Sprite, workspace};
use pixelforge_render::{Image, composite};

/// 3×5 capitals and digits, row by row ('#' = ink).
fn glyph(c: char) -> [&'static str; 5] {
    match c.to_ascii_uppercase() {
        'A' => ["###", "#.#", "###", "#.#", "#.#"],
        'B' => ["##.", "#.#", "##.", "#.#", "##."],
        'C' => ["###", "#..", "#..", "#..", "###"],
        'D' => ["##.", "#.#", "#.#", "#.#", "##."],
        'E' => ["###", "#..", "##.", "#..", "###"],
        'F' => ["###", "#..", "##.", "#..", "#.."],
        'G' => ["###", "#..", "#.#", "#.#", "###"],
        'H' => ["#.#", "#.#", "###", "#.#", "#.#"],
        'I' => ["###", ".#.", ".#.", ".#.", "###"],
        'J' => ["..#", "..#", "..#", "#.#", "###"],
        'K' => ["#.#", "#.#", "##.", "#.#", "#.#"],
        'L' => ["#..", "#..", "#..", "#..", "###"],
        'M' => ["#.#", "###", "###", "#.#", "#.#"],
        'N' => ["##.", "#.#", "#.#", "#.#", "#.#"],
        'O' => ["###", "#.#", "#.#", "#.#", "###"],
        'P' => ["###", "#.#", "###", "#..", "#.."],
        'Q' => ["###", "#.#", "#.#", "###", "..#"],
        'R' => ["##.", "#.#", "##.", "#.#", "#.#"],
        'S' => ["###", "#..", "###", "..#", "###"],
        'T' => ["###", ".#.", ".#.", ".#.", ".#."],
        'U' => ["#.#", "#.#", "#.#", "#.#", "###"],
        'V' => ["#.#", "#.#", "#.#", "#.#", ".#."],
        'W' => ["#.#", "#.#", "###", "###", "#.#"],
        'X' => ["#.#", "#.#", ".#.", "#.#", "#.#"],
        'Y' => ["#.#", "#.#", ".#.", ".#.", ".#."],
        'Z' => ["###", "..#", ".#.", "#..", "###"],
        '0' => ["###", "#.#", "#.#", "#.#", "###"],
        '1' => [".#.", "##.", ".#.", ".#.", "###"],
        '2' => ["###", "..#", "###", "#..", "###"],
        '3' => ["###", "..#", "###", "..#", "###"],
        '4' => ["#.#", "#.#", "###", "..#", "..#"],
        '5' => ["###", "#..", "###", "..#", "###"],
        '6' => ["###", "#..", "###", "#.#", "###"],
        '7' => ["###", "..#", "..#", "..#", "..#"],
        '8' => ["###", "#.#", "###", "#.#", "###"],
        '9' => ["###", "#.#", "###", "..#", "###"],
        '_' => ["...", "...", "...", "...", "###"],
        '-' => ["...", "...", "###", "...", "..."],
        '.' => ["...", "...", "...", "...", ".#."],
        _ => ["...", "...", "...", "...", "..."],
    }
}

fn text(img: &mut Image, x: usize, y: usize, s: &str, scale: usize, ink: Rgba) {
    for (i, c) in s.chars().enumerate() {
        for (row, bits) in glyph(c).iter().enumerate() {
            for (col, b) in bits.chars().enumerate() {
                if b == '#' {
                    fill(img, x + (i * 4 + col) * scale, y + row * scale, scale, scale, ink);
                }
            }
        }
    }
}

fn fill(img: &mut Image, x: usize, y: usize, w: usize, h: usize, c: Rgba) {
    for yy in y..(y + h).min(img.height) {
        for xx in x..(x + w).min(img.width) {
            img.put(xx, yy, c);
        }
    }
}

/// Draw `src` at (x, y), each pixel `scale`² (transparent pixels skipped).
fn blit(img: &mut Image, src: &Image, x: usize, y: usize, scale: usize) {
    for sy in 0..src.height {
        for sx in 0..src.width {
            let c = src.pixel(sx, sy);
            if c[3] >= 128 {
                fill(img, x + sx * scale, y + sy * scale, scale, scale, c);
            }
        }
    }
}

fn crop(src: &Image, x: usize, y: usize, w: usize, h: usize) -> Image {
    let mut out = Image::new(w, h);
    for yy in 0..h {
        for xx in 0..w {
            out.put(xx, yy, src.pixel(x + xx, y + yy));
        }
    }
    out
}

/// A pond-like patch painted with a terrain, as the editor would auto-tile it.
fn patch(ts: &Sprite, sheet: &Image, terrain: usize) -> Image {
    const SHAPE: [&str; 6] = ["........", ".###....", ".####.#.", "..####..", "...#....", "........"];
    let (tw, th) = (ts.tile_size.unwrap()[0], ts.tile_size.unwrap()[1]);
    let (cols, rows) = (SHAPE[0].len(), SHAPE.len());
    let on = |x: i32, y: i32| x < 0 || y < 0 || x >= cols as i32 || y >= rows as i32 || SHAPE[y as usize].as_bytes()[x as usize] == b'#';
    let offs = [(0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1)];
    let mut out = Image::new(cols * tw, rows * th);
    let tile = |i: usize| ts.tile_origin(i).map(|(ox, oy)| crop(sheet, ox, oy, tw, th));
    for (y, line) in SHAPE.iter().enumerate() {
        for x in 0..cols {
            if let Some(t) = tile(0) {
                blit(&mut out, &t, x * tw, y * th, 1);
            }
            let (xi, yi) = (x as i32, y as i32);
            if line.as_bytes()[x] != b'#' {
                continue;
            }
            let mut m = 0u8;
            for (bit, (dx, dy)) in offs.iter().enumerate() {
                // Off the patch counts as "not this terrain" so the shape reads as a pond.
                let inside = xi + dx >= 0 && yi + dy >= 0 && xi + dx < cols as i32 && yi + dy < rows as i32;
                if inside && on(xi + dx, yi + dy) {
                    m |= 1 << bit;
                }
            }
            if let Some(i) = ts.terrains[terrain].tiles.get(&reduce_mask(m).to_string())
                && let Some(t) = tile(*i as usize)
            {
                blit(&mut out, &t, x * tw, y * th, 1);
            }
        }
    }
    out
}

/// The pictures in an asset's row.
fn pictures(dir: &Path, a: &Asset) -> Vec<Image> {
    let Ok(s) = workspace::load_sprite(dir, &a.name) else { return Vec::new() };
    if a.kind == AssetKind::Tileset || s.tile_size.is_some() && !s.terrains.is_empty() {
        let sheet = composite(&s, 0, None);
        let [tw, th] = s.tile_size.unwrap();
        let mut v = vec![crop(&sheet, 0, 0, tw, th)];
        v.extend((0..s.terrains.len()).map(|t| patch(&s, &sheet, t)));
        return v;
    }
    let character = s.tags.iter().any(|t| t.name.ends_with("_down") || t.name.ends_with("_left"));
    let frames: Vec<usize> = if !character {
        let n = s.frame_count();
        let step = n.div_ceil(8).max(1);
        (0..n).step_by(step).collect()
    } else {
        // A character: each animation's first frame, then the first walk cycle.
        let mut f: Vec<usize> = s.tags.iter().map(|t| t.start).collect();
        if let Some(w) = s.tags.iter().find(|t| t.name == "walk_down").or_else(|| s.tags.iter().find(|t| t.name == "walk_right")) {
            f.extend(w.start + 1..=w.end);
        }
        f
    };
    frames.into_iter().map(|f| composite(&s, f, None)).collect()
}

pub fn render(dir: &Path, assets: &[&Asset], scale: usize, out: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let (bg, card, ink) = ([236, 228, 212, 255], [214, 204, 186, 255], [60, 44, 36, 255]);
    let pad = 4 * scale;
    let label = 5 * scale + 2 * scale;
    // A character to stand next to every prop, faded, so sizes can be compared.
    let is_character = |s: &Sprite| s.tags.iter().any(|t| t.name.ends_with("_down") || t.name.ends_with("_right"));
    let sprites: Vec<Option<Sprite>> = assets.iter().map(|a| workspace::load_sprite(dir, &a.name).ok()).collect();
    let reference = sprites
        .iter()
        .flatten()
        .filter(|s| is_character(s))
        .min_by_key(|s| s.name != "hero")
        .map(|s| {
            let mut img = composite(s, 0, None);
            for y in 0..img.height {
                for x in 0..img.width {
                    let c = img.pixel(x, y);
                    if c[3] >= 128 {
                        img.put(x, y, [((c[0] as u16 + 2 * card[0] as u16) / 3) as u8, ((c[1] as u16 + 2 * card[1] as u16) / 3) as u8, ((c[2] as u16 + 2 * card[2] as u16) / 3) as u8, 255]);
                    }
                }
            }
            img
        });
    let rows: Vec<(String, Vec<Image>)> = assets
        .iter()
        .zip(&sprites)
        .map(|(a, s)| {
            let mut pics = pictures(dir, a);
            let prop = s.as_ref().is_some_and(|s| s.tile_size.is_none() && !is_character(s));
            if let (true, Some(r)) = (prop, &reference) {
                pics.insert(0, r.clone());
            }
            (a.name.clone(), pics)
        })
        .collect();
    let width = rows.iter().map(|(n, p)| (p.iter().map(|i| i.width * scale + pad).sum::<usize>() + pad).max(n.len() * 4 * scale + 2 * pad)).max().unwrap_or(100);
    let height = rows.iter().map(|(_, p)| label + p.iter().map(|i| i.height).max().unwrap_or(0) * scale + 2 * pad).sum::<usize>() + pad;
    let mut img = Image::new(width, height);
    fill(&mut img, 0, 0, width, height, bg);
    let mut y = pad;
    for (name, pics) in &rows {
        text(&mut img, pad, y, name, scale, ink);
        y += label;
        let mut x = pad;
        let h = pics.iter().map(|i| i.height).max().unwrap_or(0);
        for p in pics {
            // Bottom-aligned, so things that stand on the ground compare by height.
            let top = y + (h - p.height) * scale;
            fill(&mut img, x - scale, top - scale, p.width * scale + 2 * scale, p.height * scale + 2 * scale, card);
            blit(&mut img, p, x, top, scale);
            x += p.width * scale + pad;
        }
        y += h * scale + 2 * pad;
    }
    img.save_png(out)?;
    Ok(())
}

/// The candidates of a generated asset, numbered, the picked one outlined, 8 to a row.
pub fn candidates(pics: &[Image], picked: Option<usize>, scale: usize, out: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let (bg, card, ink, mark) = ([236, 228, 212, 255], [214, 204, 186, 255], [60, 44, 36, 255], [200, 60, 40, 255]);
    let pad = 4 * scale;
    let label = 7 * scale;
    let cw = pics.iter().map(|i| i.width).max().unwrap_or(1) * scale + pad;
    let ch = pics.iter().map(|i| i.height).max().unwrap_or(1) * scale + pad + label;
    let cols = pics.len().clamp(1, 8);
    let rows = pics.len().div_ceil(cols).max(1);
    let (w, h) = (cols * cw + pad, rows * ch + pad);
    let mut img = Image::new(w, h);
    fill(&mut img, 0, 0, w, h, bg);
    for (i, p) in pics.iter().enumerate() {
        let (x, y) = (pad + (i % cols) * cw, pad + (i / cols) * ch);
        text(&mut img, x, y, &i.to_string(), scale, if Some(i) == picked { mark } else { ink });
        let top = y + label;
        if Some(i) == picked {
            fill(&mut img, x - 2 * scale, top - 2 * scale, p.width * scale + 4 * scale, p.height * scale + 4 * scale, mark);
        }
        fill(&mut img, x - scale, top - scale, p.width * scale + 2 * scale, p.height * scale + 2 * scale, card);
        blit(&mut img, p, x, top, scale);
    }
    img.save_png(out)?;
    Ok(())
}
