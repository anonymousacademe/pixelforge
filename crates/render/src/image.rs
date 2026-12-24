//! A plain RGBA8 image, with Pillow's exact alpha compositing so renders match the Python
//! version pixel for pixel.

use std::path::Path;

use pixelforge_core::Rgba;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    /// RGBA, row-major.
    pub data: Vec<u8>,
}

impl Image {
    pub fn new(width: usize, height: usize) -> Image {
        Image { width, height, data: vec![0; width * height * 4] }
    }

    pub fn pixel(&self, x: usize, y: usize) -> Rgba {
        let i = (y * self.width + x) * 4;
        self.data[i..i + 4].try_into().unwrap()
    }

    pub fn put(&mut self, x: usize, y: usize, c: Rgba) {
        let i = (y * self.width + x) * 4;
        self.data[i..i + 4].copy_from_slice(&c);
    }

    /// Copy of a rectangle (must lie inside the image).
    pub fn crop(&self, x: usize, y: usize, w: usize, h: usize) -> Image {
        let mut out = Image::new(w, h);
        for row in 0..h {
            let src = ((y + row) * self.width + x) * 4;
            out.data[row * w * 4..(row + 1) * w * 4].copy_from_slice(&self.data[src..src + w * 4]);
        }
        out
    }

    /// Draw `src` over this image with its top-left at (x, y); parts outside are clipped.
    pub fn alpha_composite(&mut self, src: &Image, x: i64, y: i64) {
        for sy in 0..src.height {
            let dy = y + sy as i64;
            if dy < 0 || dy >= self.height as i64 {
                continue;
            }
            for sx in 0..src.width {
                let dx = x + sx as i64;
                if dx < 0 || dx >= self.width as i64 {
                    continue;
                }
                let s = src.pixel(sx, sy);
                if s[3] != 0 {
                    let d = self.pixel(dx as usize, dy as usize);
                    self.put(dx as usize, dy as usize, over(s, d));
                }
            }
        }
    }

    pub fn save_png(&self, path: &Path) -> std::io::Result<()> {
        std::fs::write(path, self.png_bytes()?)
    }

    /// The image as an RGBA PNG file's bytes.
    pub fn png_bytes(&self) -> std::io::Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, self.width as u32, self.height as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().map_err(std::io::Error::other)?;
        w.write_image_data(&self.data).map_err(std::io::Error::other)?;
        w.finish().map_err(std::io::Error::other)?;
        Ok(out)
    }

    /// Any 8-bit PNG, converted to RGBA.
    pub fn load_png(path: &Path) -> std::io::Result<Image> {
        let mut dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path)?));
        dec.set_transformations(png::Transformations::EXPAND);
        let mut reader = dec.read_info().map_err(std::io::Error::other)?;
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).map_err(std::io::Error::other)?;
        let (w, h) = (info.width as usize, info.height as usize);
        let px = |i: usize| -> Rgba {
            match info.color_type {
                png::ColorType::Rgba => buf[i * 4..i * 4 + 4].try_into().unwrap(),
                png::ColorType::Rgb => [buf[i * 3], buf[i * 3 + 1], buf[i * 3 + 2], 255],
                png::ColorType::GrayscaleAlpha => [buf[i * 2], buf[i * 2], buf[i * 2], buf[i * 2 + 1]],
                _ => [buf[i], buf[i], buf[i], 255],
            }
        };
        Ok(Image { width: w, height: h, data: (0..w * h).flat_map(px).collect() })
    }
}

/// Pillow's `alpha_composite` for one pixel (libImaging/AlphaComposite.c), integer for integer.
pub fn over(src: Rgba, dst: Rgba) -> Rgba {
    const PRECISION_BITS: u32 = 7;
    let shift_div_255 = |a: u32| ((a >> 8) + a) >> 8;
    let (sa, da) = (src[3] as u32, dst[3] as u32);
    let blend = da * (255 - sa);
    let outa255 = sa * 255 + blend;
    if outa255 == 0 {
        return [0, 0, 0, 0];
    }
    let coef1 = sa * 255 * 255 * (1 << PRECISION_BITS) / outa255;
    let coef2 = 255 * (1 << PRECISION_BITS) - coef1;
    let ch = |i: usize| {
        let t = src[i] as u32 * coef1 + dst[i] as u32 * coef2;
        (shift_div_255(t + (0x80 << PRECISION_BITS)) >> PRECISION_BITS) as u8
    };
    [ch(0), ch(1), ch(2), shift_div_255(outa255 + 0x80) as u8]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_over_anything_is_opaque() {
        assert_eq!(over([10, 20, 30, 255], [200, 200, 200, 128]), [10, 20, 30, 255]);
    }

    #[test]
    fn over_transparent_keeps_color() {
        assert_eq!(over([12, 10, 36, 110], [0, 0, 0, 0]), [12, 10, 36, 110]);
    }
}
