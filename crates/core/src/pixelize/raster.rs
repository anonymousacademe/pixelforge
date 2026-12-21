//! Plain image buffers for the pixelize pipeline: RGBA input, RGB work images and 8-bit planes.

use crate::{Error, Result};

pub type Rgb = [u8; 3];

/// An RGBA8 image, row-major. The input to pixelize; decoding files is left to the apps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl RgbaImage {
    pub fn new(width: usize, height: usize) -> RgbaImage {
        RgbaImage { width, height, data: vec![0; width * height * 4] }
    }

    pub fn from_raw(width: usize, height: usize, data: Vec<u8>) -> Result<RgbaImage> {
        if width == 0 || height == 0 || data.len() != width * height * 4 {
            return Err(Error::Invalid(format!("bad RGBA buffer: {width}x{height} with {} bytes", data.len())));
        }
        Ok(RgbaImage { width, height, data })
    }

    pub fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let i = (y * self.width + x) * 4;
        self.data[i..i + 4].try_into().unwrap()
    }

    pub fn put(&mut self, x: usize, y: usize, c: [u8; 4]) {
        let i = (y * self.width + x) * 4;
        self.data[i..i + 4].copy_from_slice(&c);
    }

    /// Copy of a rectangle, clipped to the image.
    pub fn crop(&self, x: usize, y: usize, w: usize, h: usize) -> RgbaImage {
        let (x1, y1) = ((x + w).min(self.width), (y + h).min(self.height));
        let (x, y) = (x.min(x1), y.min(y1));
        let mut out = RgbaImage::new(x1 - x, y1 - y);
        for row in y..y1 {
            let src = (row * self.width + x) * 4;
            let dst = (row - y) * out.width * 4;
            out.data[dst..dst + out.width * 4].copy_from_slice(&self.data[src..src + out.width * 4]);
        }
        out
    }

    /// True if any pixel is less than fully opaque (Python: alpha minimum below 250 counts).
    pub fn has_alpha(&self) -> bool {
        self.data.as_chunks::<4>().0.iter().any(|p| p[3] < 250)
    }
}

/// An RGB image (alpha handled separately as a [`Plane`] mask).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbImage {
    pub w: usize,
    pub h: usize,
    pub px: Vec<Rgb>,
}

impl RgbImage {
    pub fn new(w: usize, h: usize, c: Rgb) -> RgbImage {
        RgbImage { w, h, px: vec![c; w * h] }
    }

    pub fn at(&self, x: usize, y: usize) -> Rgb {
        self.px[y * self.w + x]
    }

    /// Pillow-style crop: the box may reach past the image, and outside pixels are black.
    pub fn crop(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> RgbImage {
        let mut out = RgbImage::new(x1 - x0, y1 - y0, [0, 0, 0]);
        for y in y0..y1.min(self.h) {
            for x in x0..x1.min(self.w) {
                out.px[(y - y0) * out.w + x - x0] = self.at(x, y);
            }
        }
        out
    }

    pub fn channel(&self, c: usize) -> Plane {
        Plane { w: self.w, h: self.h, v: self.px.iter().map(|p| p[c]).collect() }
    }

    pub fn from_channels(r: &Plane, g: &Plane, b: &Plane) -> RgbImage {
        let px = (0..r.v.len()).map(|i| [r.v[i], g.v[i], b.v[i]]).collect();
        RgbImage { w: r.w, h: r.h, px }
    }

    /// Apply an 8-bit plane operation to each channel (Pillow filters RGB band by band).
    pub fn per_channel(&self, f: impl Fn(&Plane) -> Plane) -> RgbImage {
        RgbImage::from_channels(&f(&self.channel(0)), &f(&self.channel(1)), &f(&self.channel(2)))
    }
}

/// One 8-bit channel ("L" image in Pillow terms): masks, alpha, ink maps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plane {
    pub w: usize,
    pub h: usize,
    pub v: Vec<u8>,
}

impl Plane {
    pub fn new(w: usize, h: usize, v: u8) -> Plane {
        Plane { w, h, v: vec![v; w * h] }
    }

    pub fn at(&self, x: usize, y: usize) -> u8 {
        self.v[y * self.w + x]
    }

    /// Pillow-style crop (outside pixels are 0).
    pub fn crop(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> Plane {
        let mut out = Plane::new(x1 - x0, y1 - y0, 0);
        for y in y0..y1.min(self.h) {
            for x in x0..x1.min(self.w) {
                out.v[(y - y0) * out.w + x - x0] = self.at(x, y);
            }
        }
        out
    }

    pub fn map(&self, f: impl Fn(u8) -> u8) -> Plane {
        Plane { w: self.w, h: self.h, v: self.v.iter().map(|&v| f(v)).collect() }
    }

    /// Bounding box (x0, y0, x1, y1) of the non-zero pixels.
    pub fn bbox(&self) -> Option<(usize, usize, usize, usize)> {
        let mut b: Option<(usize, usize, usize, usize)> = None;
        for y in 0..self.h {
            for x in 0..self.w {
                if self.at(x, y) != 0 {
                    b = Some(match b {
                        None => (x, y, x + 1, y + 1),
                        Some((a, c, d, e)) => (a.min(x), c.min(y), d.max(x + 1), e.max(y + 1)),
                    });
                }
            }
        }
        b
    }
}

/// Python's `round()`: halves go to the even neighbour.
pub fn py_round(v: f64) -> i64 {
    v.round_ties_even() as i64
}

/// Cell boundaries for `cells` target pixels across `total` source pixels (Python `_cell_edges`).
pub fn cell_edges(total: usize, cells: usize) -> Vec<usize> {
    (0..=cells).map(|i| py_round(i as f64 * total as f64 / cells as f64) as usize).collect()
}
