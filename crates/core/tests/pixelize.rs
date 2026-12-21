//! The pixelize pipeline's behaviour (FINDINGS §6 tests): grid recovery on fake pixel art,
//! tiles, gradient backdrops, palette lock, sheets, exact pixel art, and the Python test suite's
//! cases. Inputs are in tests/fixtures/pixelize (reference/make_pixelize_fixtures.py) or drawn here.

use std::path::{Path, PathBuf};

use pixelforge_core::Sprite;
use pixelforge_core::color::{Rgba, parse_hex};
use pixelforge_core::pixelize::presets::named_palette;
use pixelforge_core::pixelize::{
    Background, Cleanup, Dither, Layout, Outline, PaletteMode, PixelizeOptions, Ramp, Rect, RgbaImage, SourceKind, Target, auto_slice, grid_rects, integer_scale, pixelize,
    pixelize_sheet,
};
use serde_json::Value;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

fn load_png(path: &Path) -> RgbaImage {
    let mut dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
    dec.set_transformations(png::Transformations::EXPAND);
    let mut reader = dec.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    let n = (info.width * info.height) as usize;
    let data = match info.color_type {
        png::ColorType::Rgba => buf[..n * 4].to_vec(),
        png::ColorType::Rgb => buf[..n * 3].chunks(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        t => panic!("unexpected {t:?}"),
    };
    RgbaImage::from_raw(info.width as usize, info.height as usize, data).unwrap()
}

fn fixture(name: &str) -> RgbaImage {
    load_png(&fixtures().join("pixelize").join(name))
}

fn manifest() -> Value {
    serde_json::from_str(&std::fs::read_to_string(fixtures().join("pixelize/manifest.json")).unwrap()).unwrap()
}

/// Frame 0 of a fixture sprite, visible layers composited, transparent = `bg`.
fn truth(name: &str, crop: Option<(usize, usize, usize, usize)>, bg: [u8; 3]) -> (usize, usize, Vec<[u8; 3]>) {
    let s = Sprite::load(&fixtures().join("art").join(format!("{name}.json"))).unwrap();
    let (x0, y0, w, h) = crop.unwrap_or((0, 0, s.width, s.height));
    let mut px = vec![bg; w * h];
    for (li, layer) in s.layers.iter().enumerate() {
        if !layer.visible {
            continue;
        }
        for y in 0..h {
            for x in 0..w {
                let v = s.cels[li][0].pixels[(y0 + y) * s.width + x0 + x];
                if v != 0 {
                    let c = s.color(v);
                    px[y * w + x] = [c[0], c[1], c[2]];
                }
            }
        }
    }
    (w, h, px)
}

fn colors_of(s: &Sprite, frame: usize) -> Vec<Option<[u8; 3]>> {
    s.cels[0][frame].pixels.iter().map(|&v| (v != 0).then(|| s.color(v)).map(|c| [c[0], c[1], c[2]])).collect()
}

fn used(s: &Sprite) -> Vec<u8> {
    let mut u: Vec<u8> = s.cels.iter().flatten().flat_map(|c| c.pixels.iter().copied()).filter(|&v| v != 0).collect();
    u.sort();
    u.dedup();
    u
}

#[test]
fn grid_recovery_on_fake_pixel_art() {
    for case in manifest()["grid"].as_array().unwrap() {
        let crop = case["crop"].as_array().map(|c| {
            let v: Vec<usize> = c.iter().map(|v| v.as_u64().unwrap() as usize).collect();
            (v[0], v[1], v[2], v[3])
        });
        let bg: Vec<u8> = case["bg"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u8).collect();
        let (w, h, want) = truth(case["sprite"].as_str().unwrap(), crop, [bg[0], bg[1], bg[2]]);
        let mut pal: Vec<[u8; 3]> = want.clone();
        pal.sort();
        pal.dedup();
        let opts = PixelizeOptions {
            source: SourceKind::PixelStyled,
            target: Target::Native,
            background: Background::Keep,
            margin: 0,
            lift: 0.0,
            palette: PaletteMode::Lock(pal.iter().map(|c| [c[0], c[1], c[2], 255]).collect()),
            cleanup: Cleanup { orphans: false, min_island: 0, halo_erode: false },
            ..Default::default()
        };
        let file = case["file"].as_str().unwrap();
        let r = pixelize(&fixture(file), "g", &opts).unwrap();
        let g = r.grid.unwrap();
        let factor = case["factor"].as_f64().unwrap();
        assert!(g.used, "{file}: {:?}", r.notes);
        assert!((g.grid.period as f64 - factor).abs() < 0.15, "{file}: period {} vs {factor}", g.grid.period);
        assert_eq!((r.sprite.width, r.sprite.height), (w, h), "{file}: {:?}", r.notes);
        let got = colors_of(&r.sprite, 0);
        let exact = got.iter().zip(&want).filter(|(a, b)| **a == Some(**b)).count();
        let pct = 100.0 * exact as f64 / want.len() as f64;
        assert!(pct >= 95.0, "{file}: {pct:.1}% exact");
    }
}

#[test]
fn jpeg_input_needs_a_stronger_grid() {
    // The same image scores the same, but the JPEG gate (0.45) is stricter than PNG's (0.30).
    let img = fixture("texture_grass.png");
    let base = PixelizeOptions { source: SourceKind::PixelStyled, target: Target::Fit { w: 24, h: 24 }, background: Background::Keep, ..Default::default() };
    let png = pixelize(&img, "t", &base).unwrap().grid.unwrap();
    let jpg = pixelize(&img, "t", &PixelizeOptions { jpeg: true, ..base }).unwrap().grid.unwrap();
    if (0.30..0.45).contains(&png.grid.confidence) {
        assert!(png.used && !jpg.used);
    }
    assert!(!jpg.used || jpg.grid.confidence >= 0.45);
}

#[test]
fn tile_mode_is_exact_and_opaque() {
    for (w, h) in [(16, 16), (32, 32), (16, 24)] {
        let opts = PixelizeOptions { source: SourceKind::Texture, target: Target::Exact { w, h }, palette: PaletteMode::Lock(named_palette("endesga-32").unwrap()), outline: Outline::Darkest, ..Default::default() };
        let s = pixelize(&fixture("texture_grass.png"), "grass", &opts).unwrap().sprite;
        assert_eq!((s.width, s.height), (w, h));
        assert!(s.cels[0][0].pixels.iter().all(|&v| v != 0), "tiles have no transparent pixels (and no outline)");
    }
}

#[test]
fn ramp_mapping_uses_only_the_ramp() {
    let ramp = Ramp { name: "grass".into(), colors: ["#265c42", "#3e8948", "#63c74d"].iter().map(|c| parse_hex(c).unwrap()).collect(), weights: vec![2.0, 5.0, 2.0] };
    let opts = PixelizeOptions { source: SourceKind::Texture, target: Target::Exact { w: 16, h: 16 }, palette: PaletteMode::Ramps(vec![ramp.clone()]), ..Default::default() };
    let r = pixelize(&fixture("texture_grass.png"), "grass", &opts).unwrap();
    let s = &r.sprite;
    assert!(s.palette.iter().all(|c| ramp.colors.contains(c)));
    let counts: Vec<usize> = (1..=s.palette.len() as u8).map(|i| s.cels[0][0].pixels.iter().filter(|&&v| v == i).count()).collect();
    assert_eq!(counts.len(), 3, "all three steps used: {:?}", r.notes);
    // 2:5:2 weights, less orphan cleanup: the middle step dominates.
    let mid = s.palette.iter().position(|c| *c == ramp.colors[1]).unwrap();
    assert!(counts[mid] > counts.iter().sum::<usize>() / 3);
}

#[test]
fn gradient_background_is_removed() {
    let img = fixture("illustration_gradient.png");
    let opts = PixelizeOptions { target: Target::Fit { w: 32, h: 32 }, outline: Outline::Darkest, ..Default::default() };
    let r = pixelize(&img, "hero", &opts).unwrap();
    let s = &r.sprite;
    let px = &s.cels[0][0].pixels;
    let at = |x: usize, y: usize| px[y * s.width + x];
    assert!(r.notes.iter().any(|n| n.starts_with("background removed")), "{:?}", r.notes);
    assert_eq!((s.width, s.height), (32, 32));
    for (x, y) in [(0, 0), (31, 0), (0, 31), (31, 31), (1, 1), (30, 30)] {
        assert_eq!(at(x, y), 0, "corner {x},{y} is transparent");
    }
    assert_ne!(at(16, 16), 0);
    // The subject fills the height (1px margin), so the backdrop wasn't kept as a rectangle.
    let opaque_rows: Vec<usize> = (0..32).filter(|&y| (0..32).any(|x| at(x, y) != 0)).collect();
    assert_eq!((opaque_rows[0], *opaque_rows.last().unwrap()), (0, 31), "outline reaches the margin rows");
    let filled = px.iter().filter(|&&v| v != 0).count();
    assert!(filled < 32 * 32 * 3 / 4, "{filled} opaque: the backdrop survived");
}

#[test]
fn palette_lock_uses_only_palette_indices() {
    let pal = named_palette("endesga-32").unwrap();
    let opts = PixelizeOptions { palette: PaletteMode::Lock(pal.clone()), outline: Outline::Selective, ..Default::default() };
    let s = pixelize(&fixture("illustration_gradient.png"), "hero", &opts).unwrap().sprite;
    assert_eq!(s.palette, pal);
    assert!(used(&s).iter().all(|&v| (v as usize) <= pal.len()));
    // A palette over 61 colours is compacted to the colours used.
    let mut big: Vec<Rgba> = (0..80u8).map(|i| [i * 3, 255 - i * 3, i, 255]).collect();
    big.extend(pal);
    let s = pixelize(&fixture("illustration_gradient.png"), "hero", &PixelizeOptions { palette: PaletteMode::Lock(big.clone()), ..Default::default() }).unwrap().sprite;
    assert!(s.palette.len() <= 61 && s.palette.iter().all(|c| big.contains(c)));
}

#[test]
fn own_colours_respect_the_limit_and_sort_dark_to_light() {
    for max in [2, 4, 8] {
        let s = pixelize(&fixture("illustration_gradient.png"), "hero", &PixelizeOptions { palette: PaletteMode::Own { max }, ..Default::default() }).unwrap().sprite;
        assert!(s.palette.len() <= max && s.palette.len() >= 2, "{max}: {}", s.palette.len());
        let l: Vec<f32> = s.palette.iter().map(|c| pixelforge_core::pixelize::oklab::from_rgb([c[0], c[1], c[2]])[0]).collect();
        assert!(l.windows(2).all(|w| w[0] <= w[1]));
    }
}

#[test]
fn sheet_auto_slices_into_frames_with_one_palette() {
    let img = fixture("sheet_four.png");
    let opts = PixelizeOptions { target: Target::Fit { w: 16, h: 24 }, outline: Outline::Darkest, palette: PaletteMode::Own { max: 12 }, ..Default::default() };
    let rects = auto_slice(&img, &opts, 4).unwrap();
    assert_eq!(rects.len(), 4, "{rects:?}");
    assert!(rects.windows(2).all(|w| w[0].x + w[0].w <= w[1].x), "left to right, no overlap");
    let r = pixelize_sheet(&img, "walk", &rects, &opts, Layout::Frames).unwrap();
    let s = &r.sprite;
    assert_eq!((s.width, s.height, s.frame_count()), (16, 24, 4));
    assert!(s.palette.len() <= 13);
    // Frames share a baseline: every frame's lowest opaque row is the one above the margin.
    for f in 0..4 {
        let px = &s.cels[0][f].pixels;
        let bottom = (0..24).rev().find(|&y| (0..16).any(|x| px[y * 16 + x] != 0)).unwrap();
        assert_eq!(bottom, 23, "frame {f}");
    }
    // Frames 0 and 3 are mirror images of each other in the source.
    let (a, b) = (colors_of(s, 0), colors_of(s, 3));
    let mirrored = (0..24).flat_map(|y| (0..16).map(move |x| (x, y))).filter(|&(x, y)| a[y * 16 + x] == b[y * 16 + 15 - x]).count();
    assert!(mirrored as f64 / 384.0 > 0.85, "{mirrored}/384");
}

#[test]
fn sheet_grid_slices_into_tiles() {
    let img = fixture("texture_grass.png");
    let rects = grid_rects(img.width, img.height, 3, 3, (0, 0), (0, 0));
    assert_eq!(rects[4], Rect::new(80, 80, 80, 80));
    let opts = PixelizeOptions { source: SourceKind::Texture, target: Target::Exact { w: 16, h: 16 }, palette: PaletteMode::Lock(named_palette("endesga-32").unwrap()), ..Default::default() };
    let s = pixelize_sheet(&img, "grass_tiles", &rects, &opts, Layout::Tiles { columns: 3 }).unwrap().sprite;
    assert_eq!((s.width, s.height, s.tile_size), (48, 48, Some([16, 16])));
    assert_eq!(s.tile_count(), 9);
    assert!(s.cels[0][0].pixels.iter().all(|&v| v != 0));
}

#[test]
fn true_pixels_come_back_exactly() {
    let img = fixture("true_hero_x4.png");
    assert_eq!(integer_scale(&img), Some(4));
    let hero = Sprite::load(&fixtures().join("art/hero.json")).unwrap();
    let opts = PixelizeOptions { source: SourceKind::TruePixels, target: Target::Native, margin: 0, palette: PaletteMode::Lock(hero.palette.clone()), cleanup: Cleanup { orphans: false, ..Default::default() }, ..Default::default() };
    let r = pixelize(&img, "hero", &opts).unwrap();
    // The hero's bounding box, pixel for pixel, same palette.
    let px = &hero.cels[0][0].pixels;
    let rows: Vec<usize> = (0..16).filter(|&y| (0..16).any(|x| px[y * 16 + x] != 0)).collect();
    let cols: Vec<usize> = (0..16).filter(|&x| (0..16).any(|y| px[y * 16 + x] != 0)).collect();
    let (x0, y0) = (cols[0], rows[0]);
    let (w, h) = (cols.last().unwrap() + 1 - x0, rows.last().unwrap() + 1 - y0);
    assert_eq!((r.sprite.width, r.sprite.height), (w, h), "{:?}", r.notes);
    assert_eq!(r.sprite.palette, hero.palette);
    for y in 0..h {
        for x in 0..w {
            assert_eq!(r.sprite.cels[0][0].pixels[y * w + x], px[(y0 + y) * 16 + x0 + x], "{x},{y}");
        }
    }
}

// --- the Python test suite's cases (tests/test_pixelize.py), on the new pipeline ----------

fn gradient_img() -> RgbaImage {
    let mut img = RgbaImage::new(256, 256);
    for y in 0..256 {
        for x in 0..256 {
            img.put(x, y, [x as u8, y as u8, 255 - x as u8, 255]);
        }
    }
    img
}

/// Blue field with a red square, upscaled x`scale` with noise (noisy pixel art).
fn noisy_sprite_img(scale: usize) -> RgbaImage {
    let mut img = RgbaImage::new(16 * scale, 16 * scale);
    let mut seed = 1u32;
    for y in 0..16 * scale {
        for x in 0..16 * scale {
            let inside = (4..12).contains(&(x / scale)) && (4..12).contains(&(y / scale));
            let base: [i32; 3] = if inside { [220, 60, 60] } else { [40, 90, 200] };
            let c: [u8; 3] = std::array::from_fn(|i| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                (base[i] + ((seed >> 16) % 25) as i32 - 12).clamp(0, 255) as u8
            });
            img.put(x, y, [c[0], c[1], c[2], 255]);
        }
    }
    img
}

#[test]
fn photo_colour_count_and_dims() {
    let opts = PixelizeOptions { target: Target::Fit { w: 20, h: 20 }, palette: PaletteMode::Own { max: 6 }, background: Background::Keep, ..Default::default() };
    let s = pixelize(&gradient_img(), "g", &opts).unwrap().sprite;
    assert_eq!((s.width, s.height), (20, 20));
    assert!((2..=6).contains(&s.palette.len()));
    assert!((1..19).all(|y| (1..19).all(|x| s.cels[0][0].pixels[y * 20 + x] != 0)));
}

#[test]
fn palette_snapping_and_dither() {
    let pal: Vec<Rgba> = ["#000000", "#ff0000", "#00ff00", "#0000ff", "#ffffff"].iter().map(|c| parse_hex(c).unwrap()).collect();
    let opts = PixelizeOptions { target: Target::Fit { w: 16, h: 16 }, palette: PaletteMode::Lock(pal.clone()), background: Background::Keep, ..Default::default() };
    let s = pixelize(&gradient_img(), "g", &opts).unwrap().sprite;
    assert_eq!(s.palette, pal);
    assert!(!used(&s).is_empty() && used(&s).iter().all(|&v| (1..=5).contains(&v)));
    let bw: Vec<Rgba> = ["#000000", "#ffffff"].iter().map(|c| parse_hex(c).unwrap()).collect();
    for dither in [Dither::FloydSteinberg, Dither::Ordered2x2] {
        let opts = PixelizeOptions { target: Target::Fit { w: 24, h: 24 }, palette: PaletteMode::Lock(bw.clone()), background: Background::Keep, dither, lift: 0.0, cleanup: Cleanup { orphans: false, ..Default::default() }, ..Default::default() };
        let s = pixelize(&gradient_img(), "g", &opts).unwrap().sprite;
        let inner: std::collections::HashSet<u8> = (1..23).flat_map(|y| (1..23).map(move |x| (x, y))).map(|(x, y)| s.cels[0][0].pixels[y * 24 + x]).collect();
        assert_eq!(inner, [1, 2].into_iter().collect(), "{dither:?}");
    }
}

#[test]
fn noisy_upscaled_sprite_recovers_flat_colours() {
    // Python's "art" mode case: the grid is invisible here (edges only around the square), so
    // the target size does the work.
    let opts = PixelizeOptions { target: Target::Fit { w: 18, h: 18 }, palette: PaletteMode::Own { max: 2 }, background: Background::Keep, ..Default::default() };
    let r = pixelize(&noisy_sprite_img(8), "n", &opts).unwrap();
    let s = &r.sprite;
    assert_eq!(s.palette.len(), 2, "{:?}", r.notes);
    let at = |x: usize, y: usize| s.cels[0][0].pixels[y * 18 + x];
    assert_ne!(at(9, 9), at(1, 1), "red square vs blue field");
    assert!((1..17).all(|y| (1..17).all(|x| at(x, y) == if (5..13).contains(&x) && (5..13).contains(&y) { at(9, 9) } else { at(1, 1) })));
    // With visible pixel edges everywhere (a checker of the two colours) the grid is found.
    let mut img = noisy_sprite_img(8);
    for y in 0..128 {
        for x in 0..128 {
            if (x / 8 + y / 8) % 2 == 0 {
                let mut p = img.pixel(x, y);
                p[1] = p[1].saturating_add(90);
                img.put(x, y, p);
            }
        }
    }
    let r = pixelize(&img, "n", &PixelizeOptions { source: SourceKind::PixelStyled, target: Target::Native, palette: PaletteMode::Own { max: 4 }, background: Background::Keep, ..Default::default() }).unwrap();
    assert!(r.grid.unwrap().used, "{:?}", r.notes);
    assert_eq!((r.sprite.width, r.sprite.height), (18, 18), "{:?}", r.notes);
}

#[test]
fn outline_colour_joins_the_palette() {
    let opts = PixelizeOptions { target: Target::Fit { w: 20, h: 20 }, palette: PaletteMode::Own { max: 3 }, background: Background::Keep, outline: Outline::Color(parse_hex("#101010").unwrap()), ..Default::default() };
    let s = pixelize(&noisy_sprite_img(8), "n", &opts).unwrap().sprite;
    assert!(s.palette.contains(&parse_hex("#101010").unwrap()));
    assert_eq!(s.color(s.cels[0][0].pixels[0]), [0, 0, 0, 0], "corner stays transparent");
}

#[test]
fn transparent_png_keeps_alpha() {
    let mut img = RgbaImage::new(64, 64);
    for y in 0..64 {
        for x in 0..64 {
            if (x as i32 - 30).pow(2) + (y as i32 - 30).pow(2) <= 400 {
                img.put(x, y, [200, 100, 50, 255]);
            }
        }
    }
    let r = pixelize(&img, "ball", &PixelizeOptions { target: Target::Fit { w: 16, h: 16 }, ..Default::default() }).unwrap();
    let px = &r.sprite.cels[0][0].pixels;
    assert!(r.notes.iter().any(|n| n.contains("alpha")));
    assert_eq!(px[0], 0);
    assert_ne!(px[8 * 16 + 8], 0);
}

#[test]
fn chroma_key_removes_magenta() {
    let mut img = RgbaImage::new(80, 80);
    for y in 0..80 {
        for x in 0..80 {
            let c = if (20..60).contains(&x) && (10..70).contains(&y) { [40, 160, 60, 255] } else { [255, 0, 255, 255] };
            img.put(x, y, c);
        }
    }
    let opts = PixelizeOptions { target: Target::Fit { w: 12, h: 12 }, background: Background::Key { color: [255, 0, 255, 255], tol: 0.1 }, ..Default::default() };
    let s = pixelize(&img, "k", &opts).unwrap().sprite;
    assert_eq!(s.palette.len(), 1);
    assert_eq!(s.palette[0], [40, 160, 60, 255]);
}

#[test]
fn bad_arguments_are_errors() {
    assert!(pixelize(&gradient_img(), "g", &PixelizeOptions { target: Target::Fit { w: 2, h: 2 }, ..Default::default() }).is_err());
    assert!(pixelize(&gradient_img(), "g", &PixelizeOptions { target: Target::Fit { w: 600, h: 600 }, background: Background::Keep, ..Default::default() }).is_err());
    assert!(pixelize(&gradient_img(), "g", &PixelizeOptions { palette: PaletteMode::Lock(vec![]), ..Default::default() }).is_err());
    assert!(pixelize_sheet(&gradient_img(), "g", &[], &PixelizeOptions::default(), Layout::Frames).is_err());
}

#[test]
fn sketch_source_goes_through_the_python_path() {
    let img = load_png(&fixtures().join("../golden_pixelize/inputs/sketch_img.png"));
    let r = pixelize(&img, "s", &PixelizeOptions { source: SourceKind::Sketch, target: Target::Fit { w: 32, h: 32 }, ..Default::default() }).unwrap();
    assert!(r.notes.iter().any(|n| n == "sketch mode, 30x29 content"), "{:?}", r.notes);
    assert!(r.sprite.extra["notes"].as_str().unwrap().starts_with("pixelized: "));
}
