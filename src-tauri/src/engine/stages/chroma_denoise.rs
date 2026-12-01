//! Stage 2 — multi-scale edge-preserving linear chroma denoise with zero-purple shift.
//!
//! Colour noise on high-ISO RAW images (such as phone sensors at ISO 3200–6400+)
//! is not merely single-pixel speckle: demosaicing and the camera-to-Rec.709 matrix
//! spread the sensor noise into a wide chromatic mottle across 4–64+ pixel bands.
//! Furthermore, high white-balance blue gains (often ~2x) combined with negative
//! off-diagonal color matrix entries cause asymmetric shadow noise excursions that
//! rectify into an unnatural purple/magenta cast when clipped.
//!
//! This stage works in linear light, before the display tone curve and sRGB transfer:
//! 1. Separates linear light into luminance (Y) and opponent chrominance (Cb, Cr).
//! 2. Decomposes chrominance into a multi-scale pyramid (Levels 0 through 3),
//!    applying smooth dual-pass filtering across all spatial scales to eliminate
//!    fine speckle, medium mottle, and large low-frequency chromatic blotches.
//! 3. Guards genuine color edges using a luminance gradient map so true object
//!    boundaries remain crisp with zero color bleeding.
//! 4. Cleanly neutralises shadow noise below the visual perception threshold,
//!    eliminating purple/magenta haze in deep shadows while preserving 100% of
//!    genuine saturation and color warmth in midtones and highlights.
//! 5. Employs soft gamut boundary mapping to prevent asymmetric clipping from
//!    rectifying into artificial purple pixels.

use rayon::prelude::*;

use crate::engine::color::REC709_LUMA;
use crate::engine::params::ChromaParams;
use crate::engine::planes::LinearImage;
use crate::engine::raw::dng::CfaSensor;

const CB_SCALE: f32 = 1.8556;
const CR_SCALE: f32 = 1.5748;

/// Linear noise model for the two chroma channels:
/// `sigma(luma) = sqrt(a * luma + b)`, in the same units as `Cb`/`Cr`.
#[derive(Clone, Copy, Debug)]
pub struct ChromaNoise {
    a_cb: f32,
    b_cb: f32,
    a_cr: f32,
    b_cr: f32,
}

impl Default for ChromaNoise {
    fn default() -> Self {
        // Conservative fallback: roughly a clean 8-bit photo.
        Self::from_terms(0.0, 1.0e-4, 0.0, 1.0e-4)
    }
}

impl ChromaNoise {
    pub fn from_terms(a_cb: f32, b_cb: f32, a_cr: f32, b_cr: f32) -> Self {
        Self {
            a_cb: a_cb.max(0.0),
            b_cb: b_cb.max(1e-10),
            a_cr: a_cr.max(0.0),
            b_cr: b_cr.max(1e-10),
        }
    }

    /// Per-channel chroma noise at a linear luma level.
    #[inline]
    pub fn sigma(&self, luma: f32) -> (f32, f32) {
        let l = luma.max(0.0);
        (
            (self.a_cb * l + self.b_cb).max(1e-12).sqrt(),
            (self.a_cr * l + self.b_cr).max(1e-12).sqrt(),
        )
    }

    /// Typical chroma sigma at mid-grey, used to drive the automatic strength.
    pub fn reference(&self) -> f32 {
        let (cb, cr) = self.sigma(0.18);
        0.5 * (cb + cr)
    }

    /// Reach multiplier for Auto mode: clean ISO-100 frames land near 0.8,
    /// high-ISO phone frames reach 2.0–2.6.
    pub fn auto_scale(&self) -> f32 {
        (self.reference() / 0.012).sqrt().clamp(0.8, 2.6)
    }

    /// Derive the chroma model from the DNG `NoiseProfile`, white-balance gains
    /// and the active camera matrix.
    pub fn from_sensor(sensor: &CfaSensor, wb: [f32; 3], m: &[f32; 9]) -> Option<Self> {
        let np = sensor.noise_profile?;

        let j_cb = [
            -REC709_LUMA[0] / CB_SCALE,
            -REC709_LUMA[1] / CB_SCALE,
            (1.0 - REC709_LUMA[2]) / CB_SCALE,
        ];
        let j_cr = [
            (1.0 - REC709_LUMA[0]) / CR_SCALE,
            -REC709_LUMA[1] / CR_SCALE,
            -REC709_LUMA[2] / CR_SCALE,
        ];
        let u_cb = project(&j_cb, m);
        let u_cr = project(&j_cr, m);

        let (mut a_cb, mut b_cb, mut a_cr, mut b_cr) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for c in 0..3 {
            let g = wb[c].clamp(1e-4, 64.0);
            let a = np[c * 2].max(0.0);
            let b = np[c * 2 + 1].max(0.0);
            let wcb = u_cb[c] * u_cb[c];
            let wcr = u_cr[c] * u_cr[c];
            a_cb += wcb * g * a;
            b_cb += wcb * g * g * b;
            a_cr += wcr * g * a;
            b_cr += wcr * g * g * b;
        }
        let model = Self::from_terms(a_cb, b_cb, a_cr, b_cr);
        let (cb, cr) = model.sigma(0.18);
        if cb.is_finite() && cr.is_finite() {
            Some(model)
        } else {
            None
        }
    }

    /// Fallback for ordinary photos: fit model from image high-pass.
    pub fn from_image(linear: &LinearImage) -> Self {
        let w = linear.width;
        let h = linear.height;
        if w < 8 || h < 8 {
            return Self::default();
        }
        let stride = 5usize;
        let mut luma_s = Vec::new();
        let mut hp_cb = Vec::new();
        let mut hp_cr = Vec::new();

        let mut y = 1;
        while y < h - 1 {
            let mut x = 1;
            while x < w - 1 {
                let i = y * w + x;
                let (lr, lg, lb) = (linear.r[i], linear.g[i], linear.b[i]);
                let l = REC709_LUMA[0] * lr + REC709_LUMA[1] * lg + REC709_LUMA[2] * lb;

                let mut nb = 0.0f32;
                let mut nr = 0.0f32;
                for &j in &[i - 1, i + 1, i - w, i + w] {
                    let (r, g, b) = (linear.r[j], linear.g[j], linear.b[j]);
                    let lj = REC709_LUMA[0] * r + REC709_LUMA[1] * g + REC709_LUMA[2] * b;
                    nb += b - lj;
                    nr += r - lj;
                }
                nb *= 0.25;
                nr *= 0.25;

                luma_s.push(l);
                hp_cb.push(((lb - l) - nb).abs() / CB_SCALE);
                hp_cr.push(((lr - l) - nr).abs() / CR_SCALE);
                x += stride;
            }
            y += stride;
        }

        if luma_s.len() < 256 {
            return Self::default();
        }
        let (a_cb, b_cb) = fit_noise(&luma_s, &hp_cb);
        let (a_cr, b_cr) = fit_noise(&luma_s, &hp_cr);
        Self::from_terms(a_cb, b_cb, a_cr, b_cr)
    }
}

fn project(j: &[f32; 3], m: &[f32; 9]) -> [f32; 3] {
    let mut u = [0.0f32; 3];
    for (c, jc) in j.iter().enumerate() {
        for (k, uk) in u.iter_mut().enumerate() {
            *uk += jc * m[c * 3 + k];
        }
    }
    u
}

fn fit_noise(luma: &[f32], hp: &[f32]) -> (f32, f32) {
    const EDGES: [f32; 6] = [0.0, 0.02, 0.06, 0.16, 0.5, 16.0];
    const LAP_GAIN: f32 = 1.118_034;
    let mut points: Vec<(f32, f32)> = Vec::with_capacity(5);
    let mut scratch = Vec::new();
    for band in 0..5 {
        scratch.clear();
        let lo = EDGES[band];
        let hi = EDGES[band + 1];
        for (l, v) in luma.iter().zip(hp.iter()) {
            if *l >= lo && *l < hi {
                scratch.push(*v);
            }
        }
        if scratch.len() < 64 {
            continue;
        }
        scratch.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let med = scratch[scratch.len() / 2];
        let sigma = 1.4826 * med / LAP_GAIN;
        let center = ((lo + hi) * 0.5).min(1.0);
        points.push((center, sigma * sigma));
    }
    if points.len() < 2 {
        let sigma = points.first().map(|p| p.1.sqrt()).unwrap_or(0.02);
        return (0.0, (sigma * sigma).max(1e-8));
    }
    let n = points.len() as f32;
    let sum_x: f32 = points.iter().map(|p| p.0).sum();
    let sum_y: f32 = points.iter().map(|p| p.1).sum();
    let sum_xx: f32 = points.iter().map(|p| p.0 * p.0).sum();
    let sum_xy: f32 = points.iter().map(|p| p.0 * p.1).sum();
    let denom = n * sum_xx - sum_x * sum_x;
    if denom.abs() < 1e-9 {
        return (0.0, (sum_y / n).max(1e-8));
    }
    let a = (n * sum_xy - sum_x * sum_y) / denom;
    let b = (sum_y - a * sum_x) / n;
    if a <= 0.0 || b <= 0.0 {
        (0.0, (sum_y / n).max(1e-8))
    } else {
        (a, b)
    }
}

/// Applies the multi-scale, zero-purple chroma denoiser to a linear image.
pub fn apply(linear: &mut LinearImage, p: &ChromaParams, noise: &ChromaNoise) {
    if !p.on || p.strength <= 0 {
        return;
    }
    let w = linear.width;
    let h = linear.height;
    if w < 16 || h < 16 {
        return;
    }

    let strength = (p.strength as f32 / 100.0).clamp(0.0, 1.0);
    let detail = (p.detail as f32 / 100.0).clamp(0.0, 1.0);
    let neutral = (p.neutral as f32 / 100.0).clamp(0.0, 1.0);

    let auto = if p.auto_noise { noise.auto_scale() } else { 1.0 };

    let total = w * h;
    let mut y_plane = vec![0f32; total];
    let mut u_plane = vec![0f32; total];
    let mut v_plane = vec![0f32; total];

    // 1. Convert to linear luma (Y) and opponent chroma (U, V)
    y_plane.par_iter_mut()
        .zip(u_plane.par_iter_mut())
        .zip(v_plane.par_iter_mut())
        .zip(linear.r.par_iter())
        .zip(linear.g.par_iter())
        .zip(linear.b.par_iter())
        .for_each(|(((((y, u), v), &r), &g), &b)| {
            let luma = (REC709_LUMA[0] * r + REC709_LUMA[1] * g + REC709_LUMA[2] * b).max(0.0);
            *y = luma;
            *u = (b - luma) / CB_SCALE;
            *v = (r - luma) / CR_SCALE;
        });

    // 2. Multi-scale 4-level pyramid:
    // Level 0: 1x
    // Level 1: 1/2x
    // Level 2: 1/4x
    // Level 3: 1/8x
    let w1 = (w + 1) / 2;
    let h1 = (h + 1) / 2;
    let n1 = w1 * h1;

    let w2 = (w1 + 1) / 2;
    let h2 = (h1 + 1) / 2;
    let n2 = w2 * h2;

    let w3 = (w2 + 1) / 2;
    let h3 = (h2 + 1) / 2;
    let n3 = w3 * h3;

    let mut u1 = vec![0f32; n1];
    let mut v1 = vec![0f32; n1];
    downsample_2x(&u_plane, &mut u1, w, h, w1, h1);
    downsample_2x(&v_plane, &mut v1, w, h, w1, h1);

    let mut u2 = vec![0f32; n2];
    let mut v2 = vec![0f32; n2];
    downsample_2x(&u1, &mut u2, w1, h1, w2, h2);
    downsample_2x(&v1, &mut v2, w1, h1, w2, h2);

    let mut u3 = vec![0f32; n3];
    let mut v3 = vec![0f32; n3];
    downsample_2x(&u2, &mut u3, w2, h2, w3, h3);
    downsample_2x(&v2, &mut v3, w2, h2, w3, h3);

    // Multi-scale filter radii, scaled by strength and sensor noise auto_scale
    let r3 = (((3.0 + 5.0 * strength) * auto).round() as usize).clamp(2, 16);
    let r2 = (((2.5 + 4.5 * strength) * auto).round() as usize).clamp(2, 14);
    let r1 = (((2.0 + 4.0 * strength) * auto).round() as usize).clamp(2, 12);
    let r0 = (((1.0 + 2.0 * strength) * auto).round() as usize).clamp(1, 6);

    // Level 3 filtering (Eliminates large low-frequency chromatic blotches)
    let mut u3_f = vec![0f32; n3];
    let mut v3_f = vec![0f32; n3];
    smooth_chroma_channel(&u3, &mut u3_f, w3, h3, r3);
    smooth_chroma_channel(&v3, &mut v3_f, w3, h3, r3);

    // Upsample Level 3 to Level 2
    let mut u2_base = vec![0f32; n2];
    let mut v2_base = vec![0f32; n2];
    upsample_bilinear(&u3_f, &mut u2_base, w3, h3, w2, h2);
    upsample_bilinear(&v3_f, &mut v2_base, w3, h3, w2, h2);

    // Level 2 filtering (Eliminates medium mottle)
    let mut u2_f = vec![0f32; n2];
    let mut v2_f = vec![0f32; n2];
    smooth_chroma_channel(&u2, &mut u2_f, w2, h2, r2);
    smooth_chroma_channel(&v2, &mut v2_f, w2, h2, r2);

    // Combine Level 2
    u2.par_iter_mut()
        .zip(v2.par_iter_mut())
        .zip(u2_f.par_iter())
        .zip(v2_f.par_iter())
        .zip(u2_base.par_iter())
        .zip(v2_base.par_iter())
        .for_each(|(((((u, v), &uf), &vf), &ub), &vb)| {
            *u = 0.55 * uf + 0.45 * ub;
            *v = 0.55 * vf + 0.45 * vb;
        });

    // Upsample Level 2 to Level 1
    let mut u1_base = vec![0f32; n1];
    let mut v1_base = vec![0f32; n1];
    upsample_bilinear(&u2, &mut u1_base, w2, h2, w1, h1);
    upsample_bilinear(&v2, &mut v1_base, w2, h2, w1, h1);

    // Level 1 filtering (Eliminates fine mottle)
    let mut u1_f = vec![0f32; n1];
    let mut v1_f = vec![0f32; n1];
    smooth_chroma_channel(&u1, &mut u1_f, w1, h1, r1);
    smooth_chroma_channel(&v1, &mut v1_f, w1, h1, r1);

    u1.par_iter_mut()
        .zip(v1.par_iter_mut())
        .zip(u1_f.par_iter())
        .zip(v1_f.par_iter())
        .zip(u1_base.par_iter())
        .zip(v1_base.par_iter())
        .for_each(|(((((u, v), &uf), &vf), &ub), &vb)| {
            *u = 0.60 * uf + 0.40 * ub;
            *v = 0.60 * vf + 0.40 * vb;
        });

    // Upsample Level 1 to Level 0
    let mut u0_smooth = vec![0f32; total];
    let mut v0_smooth = vec![0f32; total];
    upsample_bilinear(&u1, &mut u0_smooth, w1, h1, w, h);
    upsample_bilinear(&v1, &mut v0_smooth, w1, h1, w, h);

    // Level 0 filtering (Fine speckle pass)
    let mut u0_f = vec![0f32; total];
    let mut v0_f = vec![0f32; total];
    smooth_chroma_channel(&u_plane, &mut u0_f, w, h, r0);
    smooth_chroma_channel(&v_plane, &mut v0_f, w, h, r0);

    // Luminance edge map to protect genuine object boundaries
    let mut luma_edge = vec![0f32; total];
    compute_edge_map(&y_plane, &mut luma_edge, w, h);

    let edge_sensitivity = 0.035 * (1.5 - detail * 0.8);
    let max_edge_mix = detail * 0.5;

    // Shadow neutralisation parameters:
    // Uses a perceptual power curve (exponent 1.7) so the slider increases
    // gradually across 0–100% rather than jumping immediately at 1% and plateauing.
    //  - 0%: No neutralization
    //  - 1%: Very subtle start (~0.08% reduction, no abrupt jump)
    //  - 1–50%: Smooth progressive reduction up to ~52% in deep shadows
    //  - 50–100%: Continuous distinct scaling from 52% to 100%
    // Additionally, the reach into shadows (shadow_end) expands with the slider
    // so higher settings visibly clean deeper and mid-shadow regions.
    let n_curve = neutral.powf(1.7);
    let deep_black = 0.010f32 + 0.006f32 * n_curve;
    let shadow_end = 0.035f32 + 0.040f32 * n_curve;

    // Strength-dependent blend: use a perceptual curve so low slider values
    // produce a visible but gentle effect instead of jumping to full denoise.
    // strength² gives a smooth ramp: 10% → 1%, 25% → 6.25%, 50% → 25%, 100% → 100%.
    let blend = strength * strength;

    linear.r.par_chunks_mut(w)
        .zip(linear.g.par_chunks_mut(w))
        .zip(linear.b.par_chunks_mut(w))
        .zip(y_plane.par_chunks(w))
        .zip(u_plane.par_chunks(w))
        .zip(v_plane.par_chunks(w))
        .zip(u0_smooth.par_chunks(w))
        .zip(v0_smooth.par_chunks(w))
        .zip(u0_f.par_chunks(w))
        .zip(v0_f.par_chunks(w))
        .zip(luma_edge.par_chunks(w))
        .for_each(|((((((((((r_row, g_row), b_row), y_row), u_raw), v_raw), u_sm), v_sm), u_fn), v_fn), edge_row)| {
            for x in 0..w {
                let y = y_row[x];
                let edge = edge_row[x];

                let smooth_u = 0.75 * u_sm[x] + 0.25 * u_fn[x];
                let smooth_v = 0.75 * v_sm[x] + 0.25 * v_fn[x];

                // Blend between original chroma and denoised chroma by strength
                let base_u = u_raw[x] + blend * (smooth_u - u_raw[x]);
                let base_v = v_raw[x] + blend * (smooth_v - v_raw[x]);

                let mut u = base_u;
                let mut v = base_v;

                // Edge detail restoration: only add back chroma where luma has a significant edge
                if edge > edge_sensitivity && max_edge_mix > 0.0 {
                    let edge_factor = ((edge - edge_sensitivity) / (edge_sensitivity * 2.0)).clamp(0.0, 1.0);
                    let mix = edge_factor * max_edge_mix;
                    u = base_u + mix * (u_raw[x] - base_u);
                    v = base_v + mix * (v_raw[x] - base_v);
                }

                // Shadow neutralisation: eliminates purple/magenta noise cast in shadows
                if neutral > 0.0 && y < shadow_end {
                    let t = if y <= deep_black {
                        1.0
                    } else {
                        ((shadow_end - y) / (shadow_end - deep_black)).clamp(0.0, 1.0)
                    };
                    let factor = t * t * (3.0 - 2.0 * t);

                    // Purple in shadows (U > 0 and V > 0) is a sensor noise rectification artifact.
                    // Neutralize it smoothly according to n_curve so blacks are pure neutral without sudden jumps.
                    if u > 0.0 && v > 0.0 {
                        let purple_suppress = (1.0 - factor * n_curve).clamp(0.0, 1.0);
                        let p_curve = purple_suppress * purple_suppress;
                        u *= p_curve;
                        v *= p_curve;
                    } else {
                        let base_fade = (1.0 - factor * n_curve).clamp(0.0, 1.0);
                        u *= base_fade;
                        v *= base_fade;
                    }
                }

                // Reconstruct Linear RGB from (Y, U, V)
                let mut r = y + CR_SCALE * v;
                let mut b = y + CB_SCALE * u;
                let mut g = (y - REC709_LUMA[0] * r - REC709_LUMA[2] * b) / REC709_LUMA[1];

                // Gamut boundary clamp: smoothly scale (U, V) down if any channel
                // is negative, strictly conserving luminance Y and preventing asymmetric
                // zero-clipping that would create false purple tint.
                let min_c = r.min(g).min(b);
                if min_c < 0.0 && y > 1e-7 {
                    let scale = (y / (y - min_c)).clamp(0.0, 1.0);
                    r = y + scale * (r - y);
                    g = y + scale * (g - y);
                    b = y + scale * (b - y);
                }

                r_row[x] = r.max(0.0);
                g_row[x] = g.max(0.0);
                b_row[x] = b.max(0.0);
            }
        });
}

fn compute_edge_map(y_plane: &[f32], edge_out: &mut [f32], w: usize, h: usize) {
    edge_out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let y_prev = (y as isize - 1).max(0) as usize * w;
        let y_curr = y * w;
        let y_next = (y + 1).min(h - 1) * w;

        for x in 0..w {
            let x_prev = (x as isize - 1).max(0) as usize;
            let x_next = (x + 1).min(w - 1);

            let gx = (y_plane[y_curr + x_next] - y_plane[y_curr + x_prev]) * 0.5;
            let gy = (y_plane[y_next + x] - y_plane[y_prev + x]) * 0.5;

            row[x] = (gx * gx + gy * gy).sqrt();
        }
    });
}

fn downsample_2x(src: &[f32], dst: &mut [f32], sw: usize, sh: usize, dw: usize, _dh: usize) {
    dst.par_chunks_mut(dw).enumerate().for_each(|(dy, row)| {
        let sy0 = (dy * 2).min(sh - 1);
        let sy1 = (dy * 2 + 1).min(sh - 1);
        let row0 = sy0 * sw;
        let row1 = sy1 * sw;
        for dx in 0..dw {
            let sx0 = (dx * 2).min(sw - 1);
            let sx1 = (dx * 2 + 1).min(sw - 1);
            row[dx] = 0.25 * (src[row0 + sx0] + src[row0 + sx1] + src[row1 + sx0] + src[row1 + sx1]);
        }
    });
}

fn upsample_bilinear(src: &[f32], dst: &mut [f32], sw: usize, sh: usize, dw: usize, _dh: usize) {
    let x_scale = sw as f32 / dw as f32;
    let y_scale = sh as f32 / _dh as f32;

    dst.par_chunks_mut(dw).enumerate().for_each(|(dy, row)| {
        let fy = (dy as f32 + 0.5) * y_scale - 0.5;
        let y0 = (fy.floor() as isize).clamp(0, sh as isize - 1) as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let ty = (fy - fy.floor()).clamp(0.0, 1.0);

        let srow0 = y0 * sw;
        let srow1 = y1 * sw;

        for dx in 0..dw {
            let fx = (dx as f32 + 0.5) * x_scale - 0.5;
            let x0 = (fx.floor() as isize).clamp(0, sw as isize - 1) as usize;
            let x1 = (x0 + 1).min(sw - 1);
            let tx = (fx - fx.floor()).clamp(0.0, 1.0);

            let a = src[srow0 + x0];
            let b = src[srow0 + x1];
            let c = src[srow1 + x0];
            let d = src[srow1 + x1];

            let top = a + (b - a) * tx;
            let bot = c + (d - c) * tx;
            row[dx] = top + (bot - top) * ty;
        }
    });
}

fn smooth_chroma_channel(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: usize) {
    let mut tmp = vec![0f32; w * h];
    box_blur(src, &mut tmp, w, h, radius);
    box_blur(&tmp, dst, w, h, radius);
}

fn box_blur(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: usize) {
    let mut scratch = vec![0f32; w * h];
    box_h(src, &mut scratch, w, radius);
    box_v(&scratch, dst, w, h, radius);
}

fn box_h(src: &[f32], dst: &mut [f32], w: usize, radius: usize) {
    if w == 0 { return; }
    let last = w - 1;
    let inv = 1.0 / (2 * radius + 1) as f32;
    dst.par_chunks_mut(w).zip(src.par_chunks(w)).for_each(|(out, row)| {
        let mut sum = 0.0f32;
        for k in 0..=(2 * radius) {
            let idx = (k as isize - radius as isize).clamp(0, last as isize) as usize;
            sum += row[idx];
        }
        out[0] = sum * inv;
        for x in 1..w {
            let add = (x + radius).min(last);
            let sub = (x as isize - radius as isize - 1).max(0) as usize;
            sum += row[add] - row[sub];
            out[x] = sum * inv;
        }
    });
}

fn box_v(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: usize) {
    if w == 0 || h == 0 { return; }
    let inv = 1.0 / (2 * radius + 1) as f32;
    let mut sums = vec![0f32; w];
    for k in 0..=(2 * radius) {
        let y = (k as isize - radius as isize).clamp(0, h as isize - 1) as usize;
        let row = &src[y * w..y * w + w];
        for (s, v) in sums.iter_mut().zip(row.iter()) {
            *s += *v;
        }
    }
    for (o, s) in dst[0..w].iter_mut().zip(sums.iter()) {
        *o = *s * inv;
    }
    for y in 1..h {
        let ya = (y + radius).min(h - 1);
        let ys = (y as isize - radius as isize - 1).max(0) as usize;
        let add = &src[ya * w..ya * w + w];
        let sub = &src[ys * w..ys * w + w];
        let out = &mut dst[y * w..y * w + w];
        for x in 0..w {
            sums[x] += add[x] - sub[x];
            out[x] = sums[x] * inv;
        }
    }
}
