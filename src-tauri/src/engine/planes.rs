//! Planar RGB image buffer used by every pipeline stage.

#[derive(Clone, Debug, Default)]
pub struct PlanarImage {
    pub width: usize,
    pub height: usize,
    pub r: Vec<u8>,
    pub g: Vec<u8>,
    pub b: Vec<u8>,
}

impl PlanarImage {
    pub fn new(width: usize, height: usize) -> Self {
        let n = width * height;
        Self {
            width,
            height,
            r: vec![0; n],
            g: vec![0; n],
            b: vec![0; n],
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.width * self.height
    }

    /// Interleaved RGBA for the canvas.
    pub fn to_rgba(&self) -> Vec<u8> {
        let n = self.len();
        let mut out = vec![255u8; n * 4];
        for i in 0..n {
            let p = i * 4;
            out[p] = self.r[i];
            out[p + 1] = self.g[i];
            out[p + 2] = self.b[i];
        }
        out
    }

    /// Used by the headless parity example; the app decodes straight into the
    /// planar buffers.
    #[allow(dead_code)]
    pub fn from_rgba(width: usize, height: usize, data: &[u8]) -> Self {
        let n = width * height;
        let mut img = Self::new(width, height);
        for i in 0..n {
            let p = i * 4;
            img.r[i] = data[p];
            img.g[i] = data[p + 1];
            img.b[i] = data[p + 2];
        }
        img
    }
}

/// Linear-light RGB working image. The colour denoise stage lives here so it
/// never sees the 8-bit gamma-encoded, shadow-lifted data: noise statistics and
/// the sensor noise model are only meaningful before the tone curve.
#[derive(Clone, Debug, Default)]
pub struct LinearImage {
    pub width: usize,
    pub height: usize,
    pub r: Vec<f32>,
    pub g: Vec<f32>,
    pub b: Vec<f32>,
}

impl LinearImage {
    pub fn new(width: usize, height: usize) -> Self {
        let n = width * height;
        Self {
            width,
            height,
            r: vec![0.0; n],
            g: vec![0.0; n],
            b: vec![0.0; n],
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.width * self.height
    }

    /// sRGB upload -> linear working set (used for non-RAW photos).
    pub fn from_srgb(img: &PlanarImage) -> Self {
        use crate::engine::color::srgb255_to_linear;
        use rayon::prelude::*;

        let n = img.len();
        let mut out = Self::new(img.width, img.height);
        let w = img.width;
        out.r
            .par_chunks_mut(w)
            .zip(out.g.par_chunks_mut(w))
            .zip(out.b.par_chunks_mut(w))
            .enumerate()
            .for_each(|(row, ((r_row, g_row), b_row))| {
                let base = row * w;
                for x in 0..w {
                    let i = base + x;
                    r_row[x] = srgb255_to_linear(img.r[i] as f32);
                    g_row[x] = srgb255_to_linear(img.g[i] as f32);
                    b_row[x] = srgb255_to_linear(img.b[i] as f32);
                }
            });
        debug_assert_eq!(n, out.len());
        out
    }

    /// Linear working set -> sRGB upload without the RAW develop tone curve.
    pub fn to_srgb(&self) -> PlanarImage {
        use crate::engine::color::linear_to_srgb255;
        use rayon::prelude::*;

        let mut out = PlanarImage::new(self.width, self.height);
        let w = self.width;
        out.r
            .par_chunks_mut(w)
            .zip(out.g.par_chunks_mut(w))
            .zip(out.b.par_chunks_mut(w))
            .enumerate()
            .for_each(|(row, ((r_row, g_row), b_row))| {
                let base = row * w;
                for x in 0..w {
                    let i = base + x;
                    r_row[x] = clamp_u8_clamped(linear_to_srgb255(self.r[i]));
                    g_row[x] = clamp_u8_clamped(linear_to_srgb255(self.g[i]));
                    b_row[x] = clamp_u8_clamped(linear_to_srgb255(self.b[i]));
                }
            });
        out
    }
}

/// Mirrors how JS writes floats into a `Uint8ClampedArray`: clamp, then round
/// half to even.
#[inline]
pub fn clamp_u8_clamped(v: f32) -> u8 {
    if v <= 0.0 {
        0
    } else if v >= 255.0 {
        255
    } else {
        let r = (v as f64).round_ties_even();
        r.clamp(0.0, 255.0) as u8
    }
}

/// Mirrors the `(v + 0.5) | 0` quantisation used by the develop cache in the
/// original engine.
#[inline]
pub fn quantize_develop(v: f32) -> u8 {
    if v <= 0.0 {
        0
    } else if v >= 255.0 {
        255
    } else {
        ((v + 0.5) as i32).min(255) as u8
    }
}

/// Floating point Rec.709 YCbCr working set shared by the chroma and luma
/// stages, mirroring the buffers the original engine kept for both filters.
#[derive(Clone, Debug, Default)]
pub struct Ycbcr {
    pub width: usize,
    pub height: usize,
    pub y: Vec<f32>,
    pub cb: Vec<f32>,
    pub cr: Vec<f32>,
}

impl Ycbcr {
    pub fn from_image(img: &PlanarImage) -> Self {
        use rayon::prelude::*;

        let total = img.len();
        let mut y = vec![0f32; total];
        let mut cb = vec![0f32; total];
        let mut cr = vec![0f32; total];
        let w = img.width;

        y.par_chunks_mut(w)
            .zip(cb.par_chunks_mut(w))
            .zip(cr.par_chunks_mut(w))
            .enumerate()
            .for_each(|(row, ((yr, cbr), crr))| {
                let base = row * w;
                for x in 0..w {
                    let i = base + x;
                    let r = img.r[i] as f32;
                    let g = img.g[i] as f32;
                    let b = img.b[i] as f32;
                    let yv = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                    yr[x] = yv;
                    cbr[x] = (b - yv) / 1.8556;
                    crr[x] = (r - yv) / 1.5748;
                }
            });

        Self {
            width: img.width,
            height: img.height,
            y,
            cb,
            cr,
        }
    }

    pub fn write_to(&self, img: &mut PlanarImage) {
        use rayon::prelude::*;

        let w = self.width;
        img.r
            .par_chunks_mut(w)
            .zip(img.g.par_chunks_mut(w))
            .zip(img.b.par_chunks_mut(w))
            .enumerate()
            .for_each(|(row, ((r_row, g_row), b_row))| {
                let base = row * w;
                for x in 0..w {
                    let i = base + x;
                    let yv = self.y[i];
                    let cbv = self.cb[i];
                    let crv = self.cr[i];
                    let r = yv + 1.5748 * crv;
                    let b = yv + 1.8556 * cbv;
                    let g = (yv - 0.2126 * r - 0.0722 * b) / 0.7152;
                    r_row[x] = clamp_u8_clamped(r);
                    g_row[x] = clamp_u8_clamped(g);
                    b_row[x] = clamp_u8_clamped(b);
                }
            });
    }
}
